//! Phase-0 spike: connect over SSH, reach Docker, and time every step.
//!
//! cargo run -p nem-remote --example spike -- \
//!     --host 127.0.0.1 --port 2222 --user deploy \
//!     --key dev/test-server/keys/id_ed25519 [--transport auto|socket|dial-stdio] [--n 20]
//!
//! Use `--agent` instead of `--key` to authenticate with ssh-agent.

use std::time::{Duration, Instant};

use nem_core::{AuthMethod, ServerId, ServerProfile, TransportPreference};
use nem_docker::DockerApi;
use nem_ssh::{HostKeyCheck, SshAuth};

struct Args {
    host: String,
    port: u16,
    user: String,
    auth: SshAuth,
    transport: TransportPreference,
    n: usize,
    /// Run the "test connection" probe instead of the benchmark.
    probe: bool,
    trusted: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        host: "127.0.0.1".into(),
        port: 22,
        user: std::env::var("USER").unwrap_or_else(|_| "root".into()),
        auth: SshAuth::Agent { fingerprint: None },
        transport: TransportPreference::Auto,
        n: 20,
        probe: false,
        trusted: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--host" => a.host = val()?,
            "--port" => a.port = val()?.parse().map_err(|e| format!("--port: {e}"))?,
            "--user" => a.user = val()?,
            "--key" => {
                a.auth = SshAuth::KeyFile {
                    path: val()?.into(),
                    passphrase: std::env::var("NEM_KEY_PASSPHRASE").ok(),
                }
            }
            "--agent" => a.auth = SshAuth::Agent { fingerprint: None },
            "--transport" => {
                a.transport = match val()?.as_str() {
                    "auto" => TransportPreference::Auto,
                    "socket" => TransportPreference::SocketForward,
                    "dial-stdio" => TransportPreference::DialStdio,
                    other => return Err(format!("unknown transport {other}")),
                }
            }
            "--n" => a.n = val()?.parse().map_err(|e| format!("--n: {e}"))?,
            "--probe" => a.probe = true,
            "--trusted" => a.trusted = Some(val()?),
            "--password-env" => {
                let var = val()?;
                a.auth =
                    SshAuth::Password(std::env::var(&var).map_err(|_| format!("${var} not set"))?);
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(a)
}

fn ms(d: Duration) -> String {
    format!("{:>8.1} ms", d.as_secs_f64() * 1000.0)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .init();

    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    let profile = ServerProfile {
        id: ServerId::new("spike"),
        name: "spike".into(),
        group: "Dev".into(),
        host: args.host.clone(),
        port: args.port,
        user: args.user.clone(),
        auth: AuthMethod::Agent { fingerprint: None },
        proxy_jump: None,
        transport: args.transport,
        docker_socket: ServerProfile::DEFAULT_DOCKER_SOCKET.into(),
        production: false,
        allow_sudo: false,
    };

    if args.probe {
        let report = nem_remote::probe(&profile, args.auth, args.trusted).await;
        for s in &report.steps {
            let ms = s.ms.map(|m| format!(" ({m} ms)")).unwrap_or_default();
            println!(
                "{:<14} {:<8} {}{ms}",
                format!("{:?}", s.id),
                format!("{:?}", s.status),
                s.detail
            );
        }
        println!("host key: {:?}  ok: {}", report.host_key_status, report.ok);
        return;
    }

    println!("connecting to {}@{}:{} …", args.user, args.host, args.port);
    let host = match nem_remote::connect(
        &profile,
        args.auth,
        nem_remote::HostKeyPolicy::TrustOnFirstUse,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => {
            eprintln!("connect failed: {e}");
            std::process::exit(1);
        }
    };

    let t = host.timings();
    if let HostKeyCheck::Unknown { fingerprint } = host.host_key_check() {
        println!("host key (first use): {fingerprint}");
    }
    println!("transport: {:?}", host.transport());
    println!();
    println!("ssh connect + auth        {}", ms(t.ssh));
    println!("docker transport + ping   {}", ms(t.docker));
    println!("total connect             {}", ms(t.total));

    let started = Instant::now();
    let info = host.server_info().await.expect("server_info");
    println!("server_info (2 requests)  {}", ms(started.elapsed()));

    let started = Instant::now();
    let first = host.list_containers(true).await.expect("list_containers");
    println!("first containers list     {}", ms(started.elapsed()));

    let mut samples = Vec::with_capacity(args.n);
    for _ in 0..args.n {
        let s = Instant::now();
        host.list_containers(true).await.expect("list_containers");
        samples.push(s.elapsed());
    }
    samples.sort();
    if !samples.is_empty() {
        let avg = samples.iter().sum::<Duration>() / samples.len() as u32;
        println!(
            "warm list ×{:<3}           {} avg, {} p50, {} max",
            samples.len(),
            ms(avg).trim(),
            ms(samples[samples.len() / 2]).trim(),
            ms(*samples.last().unwrap()).trim()
        );
    }

    // /_ping does no work in the daemon: it isolates the transport cost.
    let mut pings = Vec::with_capacity(args.n);
    for _ in 0..args.n {
        let s = Instant::now();
        host.docker().ping().await.expect("ping");
        pings.push(s.elapsed());
    }
    pings.sort();
    if !pings.is_empty() {
        println!(
            "warm /_ping ×{:<3}         {} p50",
            pings.len(),
            ms(pings[pings.len() / 2]).trim()
        );
    }

    let started = Instant::now();
    let out = host.session().exec("true").await.expect("exec");
    println!(
        "ssh exec `true`           {} (exit {:?})",
        ms(started.elapsed()),
        out.exit_status
    );

    println!();
    println!(
        "Docker {} (API {}) on {}, compose {}",
        info.docker_version,
        info.api_version,
        info.os,
        info.compose_version.as_deref().unwrap_or("-")
    );
    println!(
        "{} containers ({} running), {} images",
        info.containers_total, info.containers_running, info.images
    );
    for c in &first {
        println!(
            "  {:<22} {:<12?} {:<16} {}",
            c.name,
            c.state,
            c.image,
            c.compose
                .as_ref()
                .map(|x| x.project.as_str())
                .unwrap_or("-")
        );
    }

    host.disconnect().await;
}
