//! `dit workspace`, `init` and `ui`: the workspaces on this machine, making one, and serving them
//! to the browser.

use std::process::ExitCode;

use dit_core::{DataLayout, Dit, DitError};

use super::{me_for, registry, workspace_dir, NAMED_WORKSPACE};
use crate::cli::{LayoutArg, OnOff, WorkspaceCmd};

pub(crate) fn init(layout: LayoutArg, ai: bool) -> Result<ExitCode, DitError> {
    let cwd = std::env::current_dir()?;
    let exe = std::env::current_exe()?;
    let mut dit = Dit::init_with_layout(&cwd, &exe, layout.into())?;
    println!("initialized workspace at {}", dit.root().display());
    // Say where the files went — a workspace whose layout is a
    // surprise is a workspace nobody trusts (ADR 0005).
    match dit.layout() {
        DataLayout::Root => println!(
            "layout: root — {} at the tree root, machinery in .dit/",
            dit_core::CONTENT_ROOTS.join("/")
        ),
        DataLayout::DotDir => println!("layout: dotdir — everything under .dit/"),
    }
    println!(
        "numbering: {} — issues get a #number {}",
        dit.config().numbering.as_str(),
        match dit.config().numbering {
            dit_core::Numbering::Local => "when created",
            dit_core::Numbering::OnMerge => "when their branch merges",
        },
    );
    println!(
        "templates: {} (.dit/templates/)",
        dit.templates().join(", ")
    );
    // Register it, so `dit ui` and `--workspace` know it by name.
    if let Ok(mut list) = registry() {
        if let Ok(name) = list.add(None, dit.root(), false) {
            println!("registered as workspace {name} (`dit workspace list`)");
        }
    }
    if ai {
        let report = dit.write_agent_docs(&dit_core::AgentDocOptions::default())?;
        println!(
            "agent guide: {} — pointed at from {}",
            dit_core::AGENT_DOC_PATH,
            report.pointers.join(", ")
        );
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn ui(
    host: String,
    port: u16,
    all: bool,
    stop_with_parent: bool,
    explicit: Option<&str>,
) -> Result<ExitCode, DitError> {
    STOP_WITH_PARENT.store(stop_with_parent, std::sync::atomic::Ordering::Relaxed);
    let dir = workspace_dir()?;
    let display_host = if host == "0.0.0.0" {
        "127.0.0.1".to_owned()
    } else {
        host.clone()
    };
    if all {
        let config = dit_core::config_dir().ok_or_else(|| {
            DitError::Refuse("there is no home folder to keep the workspace list in".into())
        })?;
        return serve_hub(&config, &host, &display_host, port, explicit, "/");
    }
    // One server for every workspace on this machine (ADR 0028),
    // opened at the one asked for. A repository that is not a
    // workspace keeps its read-only code map, served alone (ADR 0025).
    let is_workspace = Dit::is_workspace(&dir).unwrap_or(false);
    let config = dit_core::config_dir();
    if let (true, Some(config)) = (
        is_workspace || NAMED_WORKSPACE.get().is_some(),
        config.clone(),
    ) {
        let root = Dit::open(&dir)?.root().to_path_buf();
        let name = dit_core::Registry::load(&config)?.add(None, &root, false)?;
        return serve_hub(
            &config,
            &host,
            &display_host,
            port,
            explicit,
            &format!("/w/{name}/"),
        );
    }
    match Dit::open_for_ui(&dir) {
        Ok(dit) if dit.code_only() => {
            let token =
                dit_server::config::load_or_create_token(&dit.root().join(dit_core::CODE_DIR))?;
            let me = me_for(&dit, explicit);
            let state = dit_server::AppState::with_bind_host(dit, &me, &token, &host);
            serve_ui(
                dit_server::app(state),
                &host,
                &display_host,
                port,
                "/",
                &token,
            )
        }
        _ => match config {
            Some(config) => serve_hub(&config, &host, &display_host, port, explicit, "/"),
            None => Err(Dit::not_a_workspace()),
        },
    }
}
/// Ask the OS to open `url`. A failure here must not take the server down:
/// the URL is already on stdout, and a detached opener process is not worth
/// an exit code.
fn open_browser(url: &str) {
    use std::io::IsTerminal;
    // Piped stdout means a script or a test is driving dit — a browser
    // window opening on behalf of a pipeline is a surprise nobody wants.
    if !std::io::stdout().is_terminal() {
        return;
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(url).spawn();
}

/// Serve every registered workspace (ADR 0028) and open `path` in the
/// browser — `/w/<name>/`, or `/` for the default or the first-run page.
fn serve_hub(
    config: &std::path::Path,
    host: &str,
    display_host: &str,
    port: u16,
    me: Option<&str>,
    path: &str,
) -> Result<ExitCode, DitError> {
    let token = dit_server::config::load_or_create_token(config)?;
    let workspace_root =
        dit_core::default_workspace_root().unwrap_or_else(|| config.join("workspaces"));
    let hub = dit_server::Hub::new(dit_server::HubOptions {
        token: token.clone(),
        bind_host: host.to_owned(),
        me: me.map(str::to_owned),
        config_dir: config.to_path_buf(),
        workspace_root,
        driver: std::env::current_exe()?,
        live_updates: true,
        folder_chooser: dit_server::system_folder_chooser(),
        team: None,
        ssh_home: dit_core::home().unwrap_or_else(|| config.to_path_buf()),
    });
    with_background_sync(config, None, || {
        serve_ui(
            dit_server::hub_app(hub),
            host,
            display_host,
            port,
            path,
            &token,
        )
    })
}

/// Run `serve` with background sync (ADR 0036) for the workspaces this
/// machine switched on; the sync stops with the server.
fn with_background_sync(
    config: &std::path::Path,
    team_root: Option<std::path::PathBuf>,
    serve: impl FnOnce() -> Result<ExitCode, DitError>,
) -> Result<ExitCode, DitError> {
    let stop_sync = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let supervisor = dit_core::sync_loop::supervise(
        config.to_path_buf(),
        std::sync::Arc::clone(&stop_sync),
        team_root,
    );
    let served = serve();
    stop_sync.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Ok(supervisor) = supervisor {
        let _ = supervisor.join();
    }
    served
}

/// `dit serve --reset-password <alias>` (ADR 0037): the link an admin makes
/// on the page, for when no admin can sign in. The running server reads the
/// same file, so it needs no restart.
pub(crate) fn reset_password(public_url: &str, alias: &str) -> Result<ExitCode, DitError> {
    let config = dit_core::config_dir().ok_or_else(|| {
        DitError::Refuse("there is no home folder to keep the server's people in".into())
    })?;
    let gate = dit_server::TeamGate::open(public_url, &config).map_err(DitError::Refuse)?;
    let url = gate.operator_reset_link(alias)?;
    println!("`{alias}` sets a new password here, once, within a day: {url}");
    Ok(ExitCode::SUCCESS)
}

/// `dit serve` (ADR 0037): every workspace under `root`, for the people in
/// this machine's team accounts, at `public_url` behind a reverse proxy.
pub(crate) fn serve(
    public_url: &str,
    root: &std::path::Path,
    port: u16,
    init: bool,
) -> Result<ExitCode, DitError> {
    let config = dit_core::config_dir().ok_or_else(|| {
        DitError::Refuse("there is no home folder to keep the server's people in".into())
    })?;
    let gate = dit_server::TeamGate::open(public_url, &config).map_err(DitError::Refuse)?;
    std::fs::create_dir_all(root).map_err(|e| {
        DitError::Refuse(format!(
            "cannot use {} for workspaces ({e}) — create it for this user, or pass --root",
            root.display()
        ))
    })?;
    let public = public_url.trim_end_matches('/').to_owned();
    if init {
        let token = gate.issue_setup_token().map_err(DitError::Refuse)?;
        println!("make the first admin within the hour: {public}/#/setup/{token}");
    } else if dit_core::team::Team::load(&config)?.accounts().is_empty() {
        eprintln!("dit: nobody can sign in yet — start once with --init to make the first admin");
    }
    let hub = dit_server::Hub::new(dit_server::HubOptions {
        // Team mode never accepts it; the hub still wants one.
        token: dit_core::generate_token()?,
        bind_host: "127.0.0.1".into(),
        me: None,
        config_dir: config.clone(),
        workspace_root: root.to_path_buf(),
        driver: std::env::current_exe()?,
        live_updates: true,
        // A server never opens a window on its own screen (ADR 0030).
        folder_chooser: None,
        team: Some(gate),
        ssh_home: dit_core::home().unwrap_or_else(|| config.clone()),
    });
    dit_server::log_for_operators();
    // A team server's sync loops are confined like its workspaces (ADR 0037),
    // and hold what collides with the forge in its own clones (ADR 0040).
    with_background_sync(&config, Some(root.to_path_buf()), || {
        run_server(dit_server::hub_app(hub), "127.0.0.1", port, move || {
            println!("DIT team server on 127.0.0.1:{port}, published at {public}");
        })
    })
}

/// `dit ui --stop-with-parent`: set once, read when serving starts.
static STOP_WITH_PARENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bind, announce, open the browser at `path`, and serve until stopped.
fn serve_ui(
    app: dit_server::Router,
    host: &str,
    display_host: &str,
    port: u16,
    path: &str,
    token: &str,
) -> Result<ExitCode, DitError> {
    let url = format!("http://{display_host}:{port}{path}#token={token}");
    let base = format!("http://{display_host}:{port}{path}");
    run_server(app, host, port, move || {
        println!("DIT listening on {base}");
        println!("open: {url}");
        open_browser(&url);
    })
}

/// Bind, call `on_ready`, and serve until stopped — gracefully, so a write
/// in flight finishes its commit.
fn run_server(
    app: dit_server::Router,
    host: &str,
    port: u16,
    on_ready: impl FnOnce() + Send + 'static,
) -> Result<ExitCode, DitError> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(dit_server::serve_until(
            app,
            host.to_owned(),
            port,
            on_ready,
            async {
                if STOP_WITH_PARENT.load(std::sync::atomic::Ordering::Relaxed) {
                    tokio::select! {
                        () = dit_server::stop_signal() => {}
                        () = parent_gone() => {}
                    }
                } else {
                    dit_server::stop_signal().await;
                }
            },
            dit_server::STOP_GRACE,
        ))
        .map_err(|e| {
            // A taken port is almost always another dit ui or dit-server
            // still holding it; say so instead of a bare OS error.
            if e.kind() == std::io::ErrorKind::AddrInUse {
                std::io::Error::new(
                    e.kind(),
                    format!("{e} — is another dit ui or dit-server on port {port}?"),
                )
            } else {
                e
            }
        })?;
    Ok(ExitCode::SUCCESS)
}

/// `dit workspace …` (ADR 0028).
pub(crate) fn workspace(cmd: WorkspaceCmd) -> Result<ExitCode, DitError> {
    let mut registry = registry()?;
    match cmd {
        WorkspaceCmd::List => {
            let default = registry.default_entry().map(|w| w.name.clone());
            if registry.workspaces().is_empty() {
                println!("no workspaces registered yet — `dit workspace new <name>` makes one");
            }
            for w in registry.workspaces() {
                let mark = if Some(&w.name) == default.as_ref() {
                    "*"
                } else {
                    " "
                };
                let sync = w
                    .sync_every
                    .map(|secs| format!("  (syncs every {secs}s)"))
                    .unwrap_or_default();
                println!("{mark} {:<20} {}{sync}", w.name, w.path.display());
            }
        }
        WorkspaceCmd::Current => {
            let dir = workspace_dir()?;
            if !Dit::is_workspace(&dir)? {
                return Err(Dit::not_a_workspace());
            }
            let root = Dit::open(&dir)?.root().to_path_buf();
            let canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
            match registry.workspaces().iter().find(|w| w.path == canonical) {
                Some(w) => println!("{} {}", w.name, w.path.display()),
                None => println!(
                    "{} (not registered — `dit workspace add {}` gives it a name)",
                    root.display(),
                    root.display()
                ),
            }
        }
        WorkspaceCmd::New { name, at } => {
            let root = match at {
                Some(at) => at,
                None => dit_core::default_workspace_root().ok_or_else(|| {
                    DitError::Refuse("there is no home folder to make it in — pass --at".into())
                })?,
            };
            let path = registry.create(&name, &root, &std::env::current_exe()?)?;
            println!("workspace {name} is ready at {}", path.display());
        }
        WorkspaceCmd::Add { path, name } => {
            let name = registry.add(name.as_deref(), &path, false)?;
            println!("registered as {name}");
        }
        WorkspaceCmd::Remove { name } => {
            registry.remove(&name)?;
            println!("{name} is off the list; its files are where they were");
        }
        WorkspaceCmd::Use { name } => {
            registry.set_default(&name)?;
            println!("{name} is the default");
        }
        WorkspaceCmd::Sync { name, state, every } => match state {
            OnOff::On => {
                registry.set_sync(&name, Some(every))?;
                println!(
                    "{name} syncs every {every}s while dit ui, dit serve or the menu bar app runs on this machine"
                );
            }
            OnOff::Off => {
                registry.set_sync(&name, None)?;
                println!("{name} no longer syncs in the background on this machine");
            }
        },
    }
    Ok(ExitCode::SUCCESS)
}
/// Resolves once the process that started this one has exited — on Unix a
/// process whose parent dies is handed to another, so its parent id changes.
async fn parent_gone() {
    #[cfg(unix)]
    {
        let started_by = std::os::unix::process::parent_id();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if std::os::unix::process::parent_id() != started_by {
                return;
            }
        }
    }
    #[cfg(not(unix))]
    std::future::pending::<()>().await;
}
