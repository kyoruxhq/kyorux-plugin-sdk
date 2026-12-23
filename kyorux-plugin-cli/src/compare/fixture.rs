use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use tokio::{net::TcpListener, task::JoinHandle, time::timeout};

use super::{
    case::{Case, Response},
    wire::{self, Message},
};

struct State {
    calls: Vec<Message>,
    next: usize,
    error: Option<String>,
}

struct Server {
    name: String,
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start(
        name: String,
        port: u16,
        mut responses: Vec<Response>,
        repeat: bool,
    ) -> Result<Self> {
        for reply in &mut responses {
            for (name, value) in [
                ("Date", "Mon, 01 Jan 2024 00:00:00 GMT"),
                ("Server", "stub"),
            ] {
                if !reply
                    .headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case(name))
                {
                    reply.headers.push((name.into(), value.into()));
                }
            }
        }
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .with_context(|| format!("binding {name} on port {port}"))?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(State {
            calls: vec![],
            next: 0,
            error: None,
        }));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            let serve = async {
                loop {
                    let (mut stream, _) = listener.accept().await?;
                    let call =
                        timeout(Duration::from_secs(10), wire::receive(&mut stream)).await??;
                    let head = call.method == "HEAD";
                    let reply = {
                        let mut s = shared.lock().unwrap();
                        s.calls.push(call);
                        let Some(reply) = responses.get(s.next) else {
                            s.error = Some("stub response list exhausted".into());
                            continue;
                        };
                        if !repeat {
                            s.next += 1;
                        }
                        reply
                    };
                    if !reply.disconnect {
                        let status = reply.status.unwrap_or(200);
                        wire::write(
                            &mut stream,
                            format!("HTTP/1.1 {status} Stub\r\n"),
                            &reply.headers,
                            reply.body.as_bytes(),
                            head,
                        )
                        .await?;
                    }
                }
            };
            let result: Result<()> = serve.await;
            if let Err(e) = result {
                shared.lock().unwrap().error = Some(e.to_string());
            }
        });
        Ok(Self {
            name,
            addr,
            state,
            task,
        })
    }
    fn drain(&self) -> Result<(String, Vec<Message>)> {
        let mut s = self.state.lock().unwrap();
        if let Some(e) = &s.error {
            bail!("{}: {e}", self.name);
        }
        Ok((self.name.clone(), std::mem::take(&mut s.calls)))
    }
}

pub struct Fixtures {
    upstream: Server,
    stubs: Vec<Server>,
}

impl Fixtures {
    pub async fn start(case: &Case) -> Result<Self> {
        let mut stubs = Vec::new();
        for stub in &case.stubs {
            stubs.push(
                Server::start(
                    format!("stubs.{}", stub.name),
                    stub.port,
                    stub.responses.clone(),
                    false,
                )
                .await?,
            );
        }
        Ok(Self {
            upstream: Server::start("upstream".into(), 0, vec![case.upstream.clone()], true)
                .await?,
            stubs,
        })
    }
    pub fn port(&self) -> u16 {
        self.upstream.addr.port()
    }
    pub fn allow(&self) -> String {
        self.stubs
            .iter()
            .map(|s| format!("http://{}", s.addr))
            .collect::<Vec<_>>()
            .join(",")
    }
    pub fn expand(&self, doc: &mut serde_json::Value) {
        use serde_json::Value;
        match doc {
            Value::String(value) => {
                for s in &self.stubs {
                    *value =
                        value.replace(&format!("${{{}}}", s.name), &format!("http://{}", s.addr));
                }
            }
            Value::Object(o) => {
                for v in o.values_mut() {
                    self.expand(v);
                }
            }
            Value::Array(a) => {
                for v in a {
                    self.expand(v);
                }
            }
            _ => {}
        }
    }
    pub async fn reset(&mut self, case: &Case) -> Result<()> {
        self.upstream =
            Server::start("upstream".into(), 0, vec![case.upstream.clone()], true).await?;
        for s in &self.stubs {
            let mut state = s.state.lock().unwrap();
            state.next = 0;
        }
        Ok(())
    }
    pub fn drain(&self) -> Result<Vec<(String, Vec<Message>)>> {
        std::iter::once(&self.upstream)
            .chain(&self.stubs)
            .map(Server::drain)
            .collect()
    }
}
