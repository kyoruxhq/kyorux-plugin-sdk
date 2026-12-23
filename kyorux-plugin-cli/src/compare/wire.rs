use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use std::net::SocketAddr;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

use super::case::Headers as InputHeaders;

pub type Headers = Vec<(String, Vec<u8>)>;

#[derive(Default)]
pub struct Message {
    pub method: String,
    pub target: String,
    pub status: u16,
    pub headers: Headers,
    pub trailers: Headers,
    pub body: Vec<u8>,
}

pub fn header_values<'a>(headers: &'a Headers, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
    headers
        .iter()
        .filter_map(move |(key, value)| key.eq_ignore_ascii_case(name).then_some(value.as_slice()))
}

pub fn owned_headers(headers: &[httparse::Header<'_>]) -> Headers {
    headers
        .iter()
        .map(|header| (header.name.to_owned(), header.value.to_vec()))
        .collect()
}

pub async fn send(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &InputHeaders,
    body: &[u8],
) -> Result<Message> {
    timeout(
        Duration::from_secs(20),
        exchange(address, method, path, headers, body),
    )
    .await
    .context("HTTP request timed out")?
}

async fn exchange(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &InputHeaders,
    body: &[u8],
) -> Result<Message> {
    let mut stream = TcpStream::connect(address).await?;
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        head.push_str("Host: localhost\r\n");
    }
    write(&mut stream, head, headers, body, false).await?;
    let mut reader = BufReader::new(stream);
    let mut head = Vec::new();
    let (status, headers) = loop {
        loop {
            let start = head.len();
            read_line(&mut reader, &mut head).await?;
            if &head[start..] == b"\r\n" {
                break;
            }
        }
        let mut storage = [httparse::EMPTY_HEADER; 256];
        let mut parsed = httparse::Response::new(&mut storage);
        ensure!(
            parsed.parse(&head)?.is_complete(),
            "incomplete HTTP response head"
        );
        let status = parsed.code.context("missing response status")?;
        if !(100..200).contains(&status) || status == 101 {
            break (status, owned_headers(parsed.headers));
        }
        head.clear();
    };

    let (body, trailers) = if method == "HEAD"
        || matches!(status, 101 | 204 | 304)
        || (method == "CONNECT" && (200..300).contains(&status))
    {
        (Vec::new(), Vec::new())
    } else {
        read_body(&mut reader, &headers, true).await?
    };
    Ok(Message {
        status,
        headers,
        trailers,
        body,
        ..Default::default()
    })
}

async fn read_line(
    reader: &mut BufReader<impl tokio::io::AsyncRead + Unpin>,
    line: &mut Vec<u8>,
) -> Result<()> {
    const MAX_HEAD: usize = 64 * 1024;
    let limit = MAX_HEAD.saturating_sub(line.len());
    let read = (&mut *reader)
        .take(limit as u64)
        .read_until(b'\n', line)
        .await?;
    ensure!(
        read > 0 && line.len() < MAX_HEAD && line.ends_with(b"\r\n"),
        "invalid or oversized HTTP response line"
    );
    Ok(())
}

async fn read_body(
    reader: &mut BufReader<impl tokio::io::AsyncRead + Unpin>,
    headers: &Headers,
    response: bool,
) -> Result<(Vec<u8>, Headers)> {
    let mut body = Vec::new();
    let codings: Vec<_> = header_values(headers, "transfer-encoding").collect();
    if !codings.is_empty() {
        ensure!(
            codings.len() == 1 && codings[0].eq_ignore_ascii_case(b"chunked"),
            "unsupported response transfer-encoding {:?}",
            codings
                .iter()
                .map(|value| String::from_utf8_lossy(value))
                .collect::<Vec<_>>(),
        );
        let mut line = Vec::new();
        loop {
            line.clear();
            read_line(reader, &mut line).await?;
            let httparse::Status::Complete((_, size)) = httparse::parse_chunk_size(&line)
                .map_err(|_| anyhow::anyhow!("invalid HTTP chunk size"))?
            else {
                bail!("incomplete HTTP chunk size");
            };
            if size == 0 {
                line.clear();
                loop {
                    let start = line.len();
                    read_line(reader, &mut line).await?;
                    if &line[start..] == b"\r\n" {
                        let mut storage = [httparse::EMPTY_HEADER; 256];
                        let httparse::Status::Complete((_, trailers)) =
                            httparse::parse_headers(&line, &mut storage)?
                        else {
                            bail!("incomplete HTTP response trailers");
                        };
                        return Ok((body, owned_headers(trailers)));
                    }
                }
            }
            read_bytes(reader, size, &mut body).await?;
            let mut ending = [0; 2];
            reader.read_exact(&mut ending).await?;
            ensure!(ending == *b"\r\n", "invalid HTTP chunk terminator");
        }
    }

    let mut lengths = header_values(headers, "content-length");
    if let Some(length) = lengths.next() {
        if lengths.any(|other| other != length) {
            bail!("conflicting response content-length headers");
        }
        read_bytes(reader, std::str::from_utf8(length)?.parse()?, &mut body).await?;
    } else if response {
        reader.take(MAX_BODY + 1).read_to_end(&mut body).await?;
        ensure!(body.len() as u64 <= MAX_BODY, "HTTP body too large");
    }
    Ok((body, Vec::new()))
}

const MAX_BODY: u64 = 64 * 1024 * 1024;

async fn read_bytes(
    reader: &mut BufReader<impl tokio::io::AsyncRead + Unpin>,
    size: u64,
    body: &mut Vec<u8>,
) -> Result<()> {
    ensure!(size <= MAX_BODY - body.len() as u64, "HTTP body too large");
    let read = reader.take(size).read_to_end(body).await?;
    ensure!(read as u64 == size, "truncated HTTP response body");
    Ok(())
}

pub async fn receive(stream: &mut TcpStream) -> Result<Message> {
    let mut reader = BufReader::new(stream);
    let mut head = Vec::new();
    loop {
        let start = head.len();
        read_line(&mut reader, &mut head).await?;
        if &head[start..] == b"\r\n" {
            break;
        }
    }
    let mut storage = [httparse::EMPTY_HEADER; 256];
    let mut request = httparse::Request::new(&mut storage);
    ensure!(request.parse(&head)?.is_complete(), "incomplete request");
    let headers = owned_headers(request.headers);
    let (body, trailers) = read_body(&mut reader, &headers, false).await?;
    Ok(Message {
        method: request.method.context("missing method")?.into(),
        target: request.path.context("missing target")?.into(),
        status: 0,
        headers,
        body,
        trailers,
    })
}

pub async fn write(
    stream: &mut TcpStream,
    mut head: String,
    headers: &InputHeaders,
    body: &[u8],
    head_only: bool,
) -> Result<()> {
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Connection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    ));
    stream.write_all(head.as_bytes()).await?;
    if !head_only {
        stream.write_all(body).await?;
    }
    Ok(())
}
