use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use signrelay_core::{
    Error, LIMIT, Password, Profile, Result, Store, agent, git, gpg, install, password, random,
};
use std::{
    env, fs,
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    process, thread,
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(version, about = "Headless OpenPGP signing for Git")]
struct Cli {
    #[command(subcommand)]
    action: Action,
    /// Use the user's global Git configuration.
    #[arg(long, global = true, conflicts_with = "local")]
    global: bool,
    /// Use this repository (default).
    #[arg(long, global = true)]
    local: bool,
    /// Full fingerprint of a signing key.
    #[arg(long, global = true)]
    key: Option<String>,
    /// Absolute GnuPG executable path for discovery or enrollment.
    #[arg(long, global = true)]
    gpg_path: Option<PathBuf>,
    /// Credential backend for init.
    #[arg(long,global=true,default_value="auto",value_parser=["auto","memory","dpapi","keychain","systemd","secret-service"])]
    backend: String,
    /// Read a single password from a private stdin pipe.
    #[arg(long, global = true)]
    password_stdin: bool,
    /// Never request terminal input.
    #[arg(long, global = true)]
    non_interactive: bool,
    /// Machine-readable management response.
    #[arg(long, global = true)]
    json: bool,
    /// Sign deadline in seconds, saved at initialization.
    #[arg(long,global=true,value_parser=clap::value_parser!(u64).range(1..=300))]
    timeout: Option<u64>,
}
#[derive(Subcommand)]
enum Action {
    /// Install this executable for the current user, independently of Git.
    Install {
        /// Report installation and PATH status without writing files.
        #[arg(long)]
        check: bool,
        /// On Unix, add ~/.local/bin to the shell startup file if needed.
        #[arg(long, conflicts_with = "check")]
        configure_shell: bool,
    },
    /// Validate credentials, store them and enable Git signing.
    Init,
    /// Connect Git to an existing enrollment.
    Enable,
    /// Remove the managed Git include.
    Disable,
    /// Show signing readiness.
    Status,
    /// Inspect Git, GnuPG and credential availability.
    Doctor,
    /// List usable local signing fingerprints.
    Keys,
    /// Unlock this profile or restart its memory agent.
    Unlock,
    /// Block signing and evict the key's agent cache.
    Lock,
    /// Delete this profile's credential. Git settings stay in place.
    Forget,
    /// Manage the selected key's memory agent.
    Agent { operation: Operation },
    /// Read binary stdin and write a detached armored signature.
    Sign,
    /// Sign a challenge and verify the result.
    Test,
    /// Restore Git scopes and remove the self-installed program and PATH entry.
    Uninstall {
        #[arg(long)]
        purge: bool,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum Operation {
    Start,
    Stop,
    Status,
}
fn deadline(seconds: u64, json: bool) {
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(seconds));
        fail(Error::Timeout, json)
    });
}
fn fail(e: Error, machine: bool) -> ! {
    let (code, name) = e.info();
    if machine {
        println!(
            "{}",
            json!({"schema_version":1,"ok":false,"error":{"code":name,"message":e.to_string()}})
        )
    } else {
        eprintln!("signrelay: {name}: {e}")
    }
    process::exit(code)
}
fn input() -> Result<Vec<u8>> {
    let mut b = Vec::new();
    io::stdin().take(LIMIT as u64 + 1).read_to_end(&mut b)?;
    if b.len() > LIMIT {
        return Err(Error::Invalid);
    }
    Ok(b)
}
fn ask(cli: &Cli) -> Result<Password> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(4100));
    if cli.password_stdin {
        if io::stdin().is_terminal() {
            return Err(Error::Invalid);
        }
        io::stdin().take(4099).read_to_end(&mut bytes)?;
    } else {
        if cli.non_interactive || !io::stdin().is_terminal() {
            return Err(Error::Locked);
        }
        let pw = Zeroizing::new(rpassword::prompt_password("GPG passphrase: ")?);
        bytes.extend_from_slice(pw.as_bytes())
    }
    password(bytes)
}
fn bridge(s: &Store, args: &[String]) -> Result<()> {
    match args {
        [status, flags, key] if status == "--status-fd=2" && flags == "-bsau" => {
            let _guard = s.signing_guard()?;
            let p = s.get(key)?;
            deadline(p.seconds, false);
            let sig = p.sign(s, &input()?)?;
            io::stdout().write_all(sig.armor.as_bytes())?;
            io::stderr().write_all(sig.status.as_bytes())?;
        }
        [options @ .., verify, file, dash]
            if verify == "--verify"
                && dash == "-"
                && options.iter().all(|a| {
                    matches!(
                        a.as_str(),
                        "--keyid-format=long" | "--status-fd=1" | "--keyid-format=LONG"
                    )
                }) =>
        {
            deadline(15, false);
            if !s
                .tool(None)?
                .verify(&PathBuf::from(file), &input()?, Duration::from_secs(14))?
            {
                return Err(Error::Gpg);
            }
        }
        _ => return Err(Error::Invalid),
    }
    Ok(())
}
fn choice(cli: &Cli, keys: &[gpg::Key], hint: Option<&str>) -> Result<gpg::Key> {
    if let Some(name) = &cli.key {
        return gpg::select(keys, Some(name));
    }
    if let Some(h) = hint
        && let Ok(k) = gpg::select(keys, Some(h))
    {
        return Ok(k);
    }
    if keys.len() < 2 || cli.non_interactive || cli.password_stdin || !io::stdin().is_terminal() {
        return gpg::select(keys, None);
    }
    for (i, k) in keys.iter().enumerate() {
        eprintln!("{}  {}  {}", i + 1, k.fingerprint, k.uid)
    }
    eprint!("Signing key number: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let n: usize = line.trim().parse().map_err(|_| Error::Key)?;
    keys.get(n.wrapping_sub(1)).cloned().ok_or(Error::Key)
}
fn forget(s: &Store, p: &Profile) -> Result<()> {
    p.remove(s)?;
    fs::remove_file(s.path(&p.key.fingerprint)?)?;
    Ok(())
}
fn init(s: &Store, cli: &Cli, hint: Option<&str>) -> Result<Value> {
    let target = git::target(cli.global)?;
    let tool = s.tool(cli.gpg_path.as_deref())?;
    let key = choice(cli, &tool.keys()?, hint)?;
    let path = s.path(&key.fingerprint)?;
    let old = if path.try_exists()? {
        Some(s.get(&key.fingerprint)?)
    } else {
        None
    };
    if let Some(prev) = &old
        && prev.available(s)
        && !cli.password_stdin
        && cli.backend == "auto"
        && cli.gpg_path.is_none()
        && cli.timeout.is_none()
    {
        git::enable(s, &target, &key.fingerprint)?;
        return Ok(
            json!({"enabled":true,"backend":prev.backend,"fingerprint":key.fingerprint,"reused":true}),
        );
    }
    let pw = ask(cli)?;
    let mut p = Profile {
        key,
        tool,
        id: random()?,
        backend: cli.backend.clone(),
        seconds: cli.timeout.unwrap_or(15),
        locked: false,
    };
    deadline(p.seconds + 20, cli.json);
    p.enroll(s, &pw)?;
    drop(pw);
    let toolfile = s.root.join(format!("{}.tool", s.ns));
    let previous = fs::read(&toolfile).ok();
    if let Err(e) = s
        .register(&p)
        .and_then(|_| git::enable(s, &target, &p.key.fingerprint))
    {
        let _ = p.remove(s);
        if let Some(prev) = old {
            s.put(&prev)?
        } else {
            let _ = fs::remove_file(path);
        }
        if let Some(b) = previous {
            signrelay_core::atomic(&toolfile, &b)?
        } else {
            let _ = fs::remove_file(toolfile);
        }
        return Err(e);
    }
    if let Some(prev) = old {
        prev.remove(s)?
    }
    Ok(
        json!({"enabled":true,"scope":scope(cli),"fingerprint":p.key.fingerprint,"backend":p.backend,"session_only":p.backend=="memory"}),
    )
}
fn scope(cli: &Cli) -> &'static str {
    if cli.global { "global" } else { "local" }
}
fn cleanup(s: &Store, purge: bool) -> Result<()> {
    git::uninstall(s)?;
    for item in fs::read_dir(&s.root)? {
        let name = item?.file_name();
        let name = name.to_string_lossy();
        let Some((ns, key)) = name.strip_suffix(".json").and_then(|v| v.split_once('-')) else {
            continue;
        };
        if ns.len() != 64
            || !ns.bytes().all(|c| c.is_ascii_hexdigit())
            || gpg::fingerprint(key).is_err()
        {
            continue;
        }
        if purge && ns == s.ns {
            forget(s, &s.get(key)?)?;
        } else if s.root.join("installation.json").exists() {
            // Don't leave detached instances of the removed executable holding credentials.
            let home = Store {
                root: s.root.clone(),
                ns: ns.to_owned(),
            };
            let p = home.get(key)?;
            if p.backend == "memory" {
                agent::stop(&home, &p)?
            }
        }
    }
    if purge {
        let tool = s.root.join(format!("{}.tool", s.ns));
        if tool.try_exists()? {
            fs::remove_file(tool)?
        }
    }
    Ok(())
}
fn manage(s: &Store, cli: &Cli) -> Result<Value> {
    use Action::*;
    if (cli.password_stdin
        && !matches!(
            cli.action,
            Init | Unlock
                | Agent {
                    operation: Operation::Start
                }
        ))
        || (cli.backend != "auto" && !matches!(cli.action, Init))
        || (cli.gpg_path.is_some() && !matches!(cli.action, Init | Keys | Doctor))
    {
        return Err(Error::Invalid);
    }
    let _guard = if matches!(
        cli.action,
        Status
            | Doctor
            | Keys
            | Test
            | Sign
            | Agent {
                operation: Operation::Status
            }
    ) {
        None
    } else {
        Some(s.guard()?)
    };
    let hint = || {
        cli.key
            .clone()
            .or_else(|| git::config("user.signingkey", cli.global))
    };
    let hint = std::cell::LazyCell::new(hint);
    let selected = || s.get(hint.as_deref().ok_or(Error::Key)?);
    match cli.action {
        Install {
            configure_shell, ..
        } => install::install(s, configure_shell),
        Init => init(s, cli, hint.as_deref()),
        Keys => Ok(json!({"keys":s.tool(cli.gpg_path.as_deref())?.keys()?})),
        Enable => {
            let p = selected()?;
            if !p.available(s) {
                return Err(Error::Locked);
            }
            git::enable(s, &git::target(cli.global)?, &p.key.fingerprint)?;
            Ok(json!({"enabled":true,"scope":scope(cli)}))
        }
        Disable => {
            git::disable(s, &git::target(cli.global)?)?;
            Ok(json!({"disabled_scope":scope(cli)}))
        }
        Uninstall { purge } => {
            let removed = install::uninstall(s, || cleanup(s, purge))?;
            Ok(json!({"restored":true,"purged":purge,"installation_removed":removed}))
        }
        Status | Doctor => {
            let p = selected().ok();
            let mut info = json!({"enabled":git::active(s,cli.global),"scope":scope(cli),"fingerprint":p.as_ref().map(|p|&p.key.fingerprint),"backend":p.as_ref().map(|p|&p.backend),"credential_available":p.as_ref().is_some_and(|p|p.available(s)),"locked":p.as_ref().map(|p|p.locked)});
            if matches!(cli.action, Doctor) {
                let tool = s.tool(cli.gpg_path.as_deref())?;
                info["gpg"] = json!({"path":tool.exe,"version":tool.version()?,"home":tool.home,"msys":tool.msys,"signing_keys":tool.keys()?.len()});
                info["git_config"] = json!(git::target(cli.global).ok());
                info["state_directory"] = json!(s.root);
                info["signing_key_configured"] = json!(hint.is_some());
            }
            Ok(info)
        }
        Agent {
            operation: Operation::Status,
        } => {
            let p = selected()?;
            Ok(json!({"running":p.backend=="memory"&&agent::running(s,&p)}))
        }
        Lock
        | Agent {
            operation: Operation::Stop,
        } => {
            let mut p = selected()?;
            if matches!(cli.action, Agent { .. }) && p.backend != "memory" {
                return Err(Error::Backend);
            }
            p.locked = true;
            s.put(&p)?;
            p.stop(s)?;
            Ok(json!({"locked":true}))
        }
        Unlock
        | Agent {
            operation: Operation::Start,
        } => {
            let mut p = selected()?;
            if p.backend == "memory" {
                if !agent::running(s, &p) {
                    let pw = ask(cli)?;
                    p.tool.check(&p.key, &pw, p.timeout())?;
                    agent::start(s, &p, &pw)?
                }
            } else if matches!(cli.action, Agent { .. }) {
                return Err(Error::Backend);
            }
            p.locked = false;
            if !p.available(s) {
                return Err(Error::Backend);
            }
            s.put(&p)?;
            Ok(json!({"locked":false,"backend":p.backend}))
        }
        Forget => {
            forget(s, &selected()?)?;
            Ok(json!({"forgotten":true}))
        }
        Sign | Test => {
            let _guard = s.signing_guard()?;
            let mut p = selected()?;
            p.seconds = cli.timeout.unwrap_or(p.seconds);
            deadline(p.seconds, cli.json);
            if matches!(cli.action, Sign) {
                if cli.json || io::stdin().is_terminal() {
                    return Err(Error::Invalid);
                }
                io::stdout().write_all(p.sign(s, &input()?)?.armor.as_bytes())?;
                Ok(Value::Null)
            } else {
                let nonce = random()?;
                let sig = p.sign(s, nonce.as_bytes())?;
                p.tool
                    .validate(&p.key, &sig, nonce.as_bytes(), p.timeout())?;
                Ok(json!({"verified":true,"fingerprint":p.key.fingerprint}))
            }
        }
    }
}
fn main() {
    agent::isolate_stdio();
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|x| x == "__serve") {
        if Store::open().and_then(|s| agent::serve(&s)).is_err() {
            process::exit(1)
        }
        return;
    }
    if args.first().is_some_and(|x| {
        x.starts_with("--status-fd") || x.starts_with("--keyid-format") || x == "--verify"
    }) {
        if let Err(e) = Store::open().and_then(|s| bridge(&s, &args)) {
            fail(e, false)
        }
        return;
    }
    let cli = Cli::try_parse().unwrap_or_else(|e| {
        if args.iter().any(|s| s == "--json") && e.use_stderr() {
            fail(Error::Invalid, true)
        } else {
            e.exit()
        }
    });
    if (cli.non_interactive || cli.password_stdin)
        && matches!(
            cli.action,
            Action::Init
                | Action::Unlock
                | Action::Agent {
                    operation: Operation::Start
                }
        )
    {
        deadline(cli.timeout.unwrap_or(15) + 30, cli.json);
    } else if !matches!(
        cli.action,
        Action::Init
            | Action::Unlock
            | Action::Agent {
                operation: Operation::Start
            }
            | Action::Sign
            | Action::Test
    ) {
        deadline(cli.timeout.unwrap_or(30), cli.json)
    }
    let result = if matches!(cli.action, Action::Install { check: true, .. }) {
        install::check()
    } else {
        Store::open().and_then(|s| manage(&s, &cli))
    };
    match result {
        Ok(data) if cli.json => println!("{}", json!({"schema_version":1,"ok":true,"data":data})),
        Ok(data) if !data.is_null() => {
            for (k, v) in data.as_object().unwrap() {
                println!(
                    "{k}: {}",
                    v.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| serde_json::to_string_pretty(v).unwrap())
                )
            }
        }
        Ok(_) => {}
        Err(e) => fail(e, cli.json),
    }
}
