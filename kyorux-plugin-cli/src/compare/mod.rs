mod case;
mod fixture;
mod gateway;
mod matching;
#[cfg(test)]
mod tests;
mod wire;

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::sleep;

use case::{Case, Config};
use fixture::Fixtures;
use gateway::Gateway;
use matching::{Fields, Report, cut};

const LIMITS: &str =
    "A pass does not prove equivalence for untested requests, speed, concurrency or security.";

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, default_value = "./compare", value_name = "DIR")]
    cases: PathBuf,
    #[arg(long, default_value = "./lua", value_name = "DIR")]
    lua: PathBuf,
    /// Component file (defaults to <name>.wasm from schema.json).
    #[arg(long, value_name = "FILE")]
    plugin: Option<PathBuf>,
    #[arg(
        long,
        default_value = "ghcr.io/kyoruxhq/kyorux-gateway:1.0.2",
        value_name = "REF"
    )]
    lua_image: String,
    #[arg(
        long,
        conflicts_with = "gateway_bin",
        default_value = "ghcr.io/kyoruxhq/kyorux-gateway:2.0.0-beta.3",
        value_name = "REF"
    )]
    gateway_image: String,
    #[arg(long, value_name = "PATH")]
    gateway_bin: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

impl Args {
    fn image(&self) -> Option<&str> {
        self.gateway_bin.is_none().then_some(&self.gateway_image)
    }
}

struct Project<'a> {
    args: &'a Args,
    name: String,
    file: PathBuf,
}

impl<'a> Project<'a> {
    fn open(args: &'a Args) -> Result<Self> {
        let name = if let Some(file) = &args.plugin {
            crate::check::component_name(file).map_err(|e| anyhow::anyhow!("{e}"))?
        } else {
            let schema: Value = serde_json::from_slice(
                &fs::read("schema.json").context("read schema.json or pass --plugin")?,
            )?;
            schema["name"]
                .as_str()
                .context("missing schema.json name")?
                .to_owned()
        };
        ensure!(
            kyorux_plugin_check::valid_name(&name),
            "invalid plugin name {name}"
        );
        let file = args
            .plugin
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("{name}.wasm")));
        ensure!(
            file.is_file(),
            "missing {}. Run kyorux-plugin build",
            file.display()
        );
        for source in ["schema.lua", "handler.lua"] {
            let path = args.lua.join("kong/plugins").join(&name).join(source);
            ensure!(path.is_file(), "missing {}", path.display());
        }
        Ok(Self { args, name, file })
    }

    async fn side(&self, case: &Case, fixtures: &Fixtures, rust: bool) -> Result<Run> {
        let gateway =
            Gateway::start(self.args, &self.name, &self.file, rust, &fixtures.allow()).await?;
        let document = |config: &Config| {
            let mut plugins = vec![json!({"name":self.name,"config":config})];
            plugins.extend(case.plugins.iter().map(|p| json!(p)));
            let mut doc = json!({
                "_format_version":"3.0",
                "services":[{"name":"echo","host":"127.0.0.1","port":fixtures.port(),"protocol":"http","retries":0,
                    "routes":[{"name":"all","paths":["/"],"strip_path":false,"preserve_host":true}]}],
                "plugins":plugins,
                "consumers":case.consumers,
            });
            fixtures.expand(&mut doc);
            doc
        };
        let rejected = gateway.configure(&document(&case.config)).await?;
        if rejected.is_some() {
            if let Some(probe) = &case.probe_config {
                ensure!(
                    gateway.configure(&document(probe)).await?.is_none(),
                    "probe_config rejected"
                );
            } else {
                return Ok(Run {
                    rejected,
                    requests: vec![],
                });
            }
        }
        let mut requests = vec![];
        for req in &case.requests {
            sleep(Duration::from_millis(req.wait_ms)).await;
            let response = wire::send(
                gateway.proxy,
                &req.method,
                &req.path,
                &req.headers,
                &req.bytes()?,
            )
            .await?;
            requests.push(matching::normalized(
                &response,
                &fixtures.drain()?,
                (gateway.proxy.port(), fixtures.port()),
            ));
        }
        if rust {
            gateway.prove(&self.name).await?;
        }
        Ok(Run { rejected, requests })
    }

    async fn compare(&self, case: &Case, report: &mut Report) -> Result<()> {
        let mut fixtures = Fixtures::start(case).await?;
        let lua = self.side(case, &fixtures, false).await.context("Lua")?;
        fixtures.reset(case).await?;
        let rust = self.side(case, &fixtures, true).await.context("Rust")?;
        if lua.rejected != rust.rejected {
            let show = |r: &Run| {
                r.rejected
                    .as_ref()
                    .map(|v| cut(&v.join(", ")))
                    .unwrap_or_else(|| "accepted".into())
            };
            bail!("configuration Lua={} Rust={}", show(&lua), show(&rust));
        }
        ensure!(
            !rust.requests.is_empty(),
            "both rejected {:?}. Supply probe_config to prove execution",
            rust.rejected
        );
        ensure!(
            case.probe_config.is_none() || rust.rejected.is_some(),
            "both accepted the configuration marked for rejection"
        );
        for (i, (a, b)) in lua.requests.iter().zip(&rust.requests).enumerate() {
            report.compare(i + 1, a, b, &case.ignore);
        }
        Ok(())
    }
}

struct Run {
    rejected: Option<Vec<String>>,
    requests: Vec<Fields>,
}

#[derive(Serialize)]
struct Summary {
    cases: Vec<Report>,
    passed: usize,
    failed: usize,
    normalized: &'static str,
    limits: &'static str,
}

fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry?.path();
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("yaml" | "yml")
        ) {
            files.push(path);
        }
    }
    ensure!(!files.is_empty(), "no YAML cases in {}", dir.display());
    files.sort();
    Ok(files)
}

async fn execute(args: &Args, reports: &mut Vec<Report>) -> Result<()> {
    let paths = files(&args.cases)?;
    let project = Project::open(args)?;
    gateway::prepare(args)?;
    for path in paths {
        let mut report = Report {
            name: path.display().to_string(),
            ..Default::default()
        };
        let result = async {
            let case = case::parse(&fs::read_to_string(&path)?)?;
            report.name = case.name.clone();
            project.compare(&case, &mut report).await
        }
        .await;
        if let Err(e) = result {
            report.differences.push(format!("{e:#}"));
        }
        reports.push(report);
    }
    Ok(())
}

pub fn run(args: Args) -> ExitCode {
    let mut cases = Vec::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("comparator runtime");
    let result = runtime.block_on(async {
        tokio::select! {
            biased;
            _=tokio::signal::ctrl_c()=>Err(anyhow::anyhow!("interrupted")),
            result=execute(&args,&mut cases)=>result,
        }
    });
    if let Err(e) = result {
        cases.push(Report {
            name: "compare".into(),
            differences: vec![format!("{e:#}")],
            ..Default::default()
        });
    }
    let passed = cases.iter().filter(|r| r.differences.is_empty()).count();
    let failed = cases.len() - passed;
    if args.json {
        println!(
            "{}",
            serde_json::to_string(&Summary {
                cases,
                passed,
                failed,
                normalized: matching::NOISE,
                limits: LIMITS
            })
            .unwrap()
        );
    } else {
        for case in cases {
            let status = if case.differences.is_empty() {
                "PASS"
            } else {
                "FAIL"
            };
            println!("{status} {}", case.name);
            for diff in case.differences {
                println!("  {diff}");
            }
            for ignore in case.ignored {
                println!("  ignored {} ({})", ignore.field, ignore.reason);
            }
        }
        println!(
            "{passed} passed, {failed} failed\nNormalized {}",
            matching::NOISE
        );
        println!("{LIMITS}");
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
