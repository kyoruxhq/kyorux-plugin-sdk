use std::{
    fs,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Output},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use tokio::time::{sleep, timeout};

use super::{Args, wire};

fn nonce() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
}

fn docker(args: &[&str]) -> Result<Output> {
    let mut cmd = Command::new("docker");
    // A terminal interrupt must not kill create before we receive its ID.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    Ok(cmd.args(args).output()?)
}

fn checked(args: &[&str]) -> Result<String> {
    let out = docker(args)?;
    ensure!(
        out.status.success(),
        "docker {} failed: {}",
        args[0],
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

pub fn prepare(args: &Args) -> Result<()> {
    if !docker(&["info", "--format", "{{.ServerVersion}}"]).is_ok_and(|o| o.status.success()) {
        bail!("Docker is required to run the Lua gateway.");
    }
    for image in std::iter::once(args.lua_image.as_str()).chain(args.image()) {
        ensure!(
            !image.starts_with('-') && !image.is_empty(),
            "invalid image {image}"
        );
        if !docker(&["image", "inspect", image])?.status.success() {
            eprintln!("Pulling {image}");
            checked(&["pull", image])?;
        }
    }
    Ok(())
}

enum Process {
    Binary(Child, PathBuf),
    Container(String),
}

impl Drop for Process {
    fn drop(&mut self) {
        match self {
            Self::Binary(child, _) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Self::Container(id) => {
                // Never look up a name or sweep by label, even on failure.
                if let Err(e) = checked(&["rm", "-f", id]) {
                    eprintln!("Failed to remove {id}: {e}");
                }
            }
        }
    }
}

impl Process {
    fn logs(&self) -> Result<String> {
        match self {
            Self::Binary(_, log) => Ok(fs::read_to_string(log)?),
            Self::Container(id) => {
                let out = docker(&["logs", id])?;
                Ok(format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stderr),
                    String::from_utf8_lossy(&out.stdout)
                ))
            }
        }
    }
}

pub struct Gateway {
    process: Process,
    pub proxy: SocketAddr,
    admin: SocketAddr,
    status: SocketAddr,
    id: String,
    _dir: tempfile::TempDir,
}

impl Gateway {
    pub async fn start(
        args: &Args,
        name: &str,
        plugin: &Path,
        rust: bool,
        allow: &str,
    ) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let id = nonce()?;
        let proxy_listener = TcpListener::bind("127.0.0.1:0")?;
        let proxy = proxy_listener.local_addr()?;
        let admin_listener = TcpListener::bind("127.0.0.1:0")?;
        let admin = admin_listener.local_addr()?;
        let status_listener = TcpListener::bind("127.0.0.1:0")?;
        let status = status_listener.local_addr()?;
        let reserved = (proxy_listener, admin_listener, status_listener);
        let mut env = vec![
            ("KONG_DATABASE", "off".to_owned()),
            ("KONG_PROXY_LISTEN", proxy.to_string()),
            ("KONG_ADMIN_LISTEN", admin.to_string()),
            ("KONG_STATUS_LISTEN", status.to_string()),
            ("KONG_ADMIN_GUI_LISTEN", "off".into()),
            ("KONG_STREAM_LISTEN", "off".into()),
            ("KONG_NGINX_MAIN_WORKER_PROCESSES", "1".into()),
        ];
        let folder = dir.path().join("plugins");
        let binary = args.gateway_bin.as_ref().filter(|_| rust);
        let mount = if rust {
            fs::create_dir(&folder)?;
            let file = folder.join("plugin.wasm");
            fs::copy(plugin, &file)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
            }
            env.push(("KYORUX_COMPARE_RUN", id.clone()));
            env.push((
                "KONG_KYORUX_PLUGIN_DIR",
                if binary.is_some() {
                    folder.display().to_string()
                } else {
                    "/plugins".into()
                },
            ));
            if !allow.is_empty() {
                env.push(("KONG_KYORUX_PLUGIN_HTTP_ALLOW", allow.to_owned()));
            }
            format!("type=bind,src={},dst=/plugins,readonly", folder.display())
        } else {
            env.push((
                "KONG_LUA_PACKAGE_PATH",
                "/lua/?.lua;/lua/?/init.lua;;".into(),
            ));
            env.push(("KONG_PLUGINS", format!("bundled,{name}")));
            format!(
                "type=bind,src={},dst=/lua,readonly",
                args.lua.canonicalize()?.display()
            )
        };
        let process = if let Some(bin) = binary {
            let log = dir.path().join("gateway.log");
            let file = fs::File::create(&log)?;
            let bin = bin.canonicalize()?;
            drop(reserved);
            let child = Command::new(bin)
                .current_dir(dir.path())
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .envs(env)
                .args(["serve", "--threads", "1", "--prefix"])
                .arg(dir.path())
                .stdout(file.try_clone()?)
                .stderr(file)
                .spawn()?;
            Process::Binary(child, log)
        } else {
            let container = format!("plugin-compare-{}", nonce()?);
            let label = format!("kyorux.compare={container}");
            let mut command = vec![
                "create",
                "--pull=never",
                "--no-healthcheck",
                "--network",
                "host",
                "--name",
                &container,
                "--label",
                &label,
                "--mount",
                &mount,
            ];
            let vars: Vec<_> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            for var in &vars {
                command.extend(["-e", var]);
            }
            if rust {
                command.extend([args.image().unwrap(), "kyorux", "serve", "--threads", "1"]);
            } else {
                command.push(&args.lua_image);
            }
            let cid = checked(&command)?;
            ensure!(
                cid.len() == 64 && cid.bytes().all(|c| c.is_ascii_hexdigit()),
                "missing Docker container ID"
            );
            let process = Process::Container(cid.clone());
            drop(reserved);
            checked(&["start", &cid])?;
            process
        };
        let mut gateway = Self {
            process,
            proxy,
            admin,
            status,
            id,
            _dir: dir,
        };
        let ready = timeout(Duration::from_secs(30), async {
            loop {
                if let Ok(response) = wire::send(admin, "GET", "/", &vec![], &[]).await
                    && response.status == 200
                {
                    return Some(response);
                }
                let stopped = match &mut gateway.process {
                    Process::Binary(child, _) => child.try_wait().ok().flatten().is_some(),
                    Process::Container(id) => {
                        checked(&["inspect", "--format", "{{.State.Running}}", id])
                            .is_ok_and(|s| s == "false")
                    }
                };
                if stopped {
                    return None;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        let Ok(Some(response)) = ready else {
            bail!("gateway did not start: {}", gateway.process.logs()?);
        };
        if rust {
            let root: Value = serde_json::from_slice(&response.body)?;
            ensure!(
                root["configuration"]["loaded_plugins"][name] == true,
                "{name} missing from loaded_plugins"
            );
        }
        Ok(gateway)
    }

    pub async fn configure(&self, doc: &Value) -> Result<Option<Vec<String>>> {
        let response = wire::send(
            self.admin,
            "POST",
            "/config?flatten_errors=1",
            &vec![("Content-Type".into(), "application/json".into())],
            &serde_json::to_vec(doc)?,
        )
        .await?;
        match response.status {
            200 | 201 | 204 => {
                // A DB-less ACK can precede the worker's router rebuild.
                timeout(Duration::from_secs(10), async {
                    loop {
                        if let Ok(resp) =
                            wire::send(self.status, "GET", "/status/ready", &vec![], &[]).await
                            && resp.status == 200
                        {
                            break;
                        }
                        sleep(Duration::from_millis(50)).await;
                    }
                })
                .await
                .context("configuration never became ready")?;
                Ok(None)
            }
            400 => {
                let body: Value = serde_json::from_slice(&response.body)?;
                let mut fields = Vec::new();
                for entity in body["flattened_errors"]
                    .as_array()
                    .with_context(|| format!("missing configuration fields: {body}"))?
                {
                    for err in entity["errors"]
                        .as_array()
                        .context("missing entity errors")?
                    {
                        let field = err["field"]
                            .as_str()
                            .context("unnamed configuration error")?;
                        fields.push(format!(
                            "{}.{}.{}",
                            entity["entity_type"], entity["entity_name"], field
                        ));
                    }
                }
                ensure!(
                    !fields.is_empty() && body["fields"].as_object().is_none_or(|o| o.is_empty()),
                    "unidentified configuration error: {body}"
                );
                fields.sort();
                fields.dedup();
                Ok(Some(fields))
            }
            status => bail!(
                "POST /config returned {status}: {}",
                String::from_utf8_lossy(&response.body)
            ),
        }
    }

    pub async fn prove(&self, name: &str) -> Result<()> {
        let marker = format!("wasm-executed {} {name}", self.id);
        for _ in 0..10 {
            if self.process.logs()?.lines().any(|line| line == marker) {
                return Ok(());
            }
            sleep(Duration::from_millis(50)).await;
        }
        bail!("no proof of Rust plugin execution for {name}")
    }
}
