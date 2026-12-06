use sandbox_core::{gateway, run, state, tui};
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "sandbox", about = "Run apps and AI agents in Apple-container micro-VMs behind a credential-injecting proxy")]
enum Cmd {
    /// Start a sandbox from a config file (stays in the foreground).
    Run {
        #[arg(short, long, default_value = "sandbox.toml")]
        file: PathBuf,
        /// Print the `container` command instead of running it.
        #[arg(long)]
        dry_run: bool,
    },
    /// List running sandboxes.
    Ls,
    /// Stop a running sandbox.
    Stop { name: String },
    /// Prebuilt agent images ("templates").
    #[command(subcommand)]
    Template(TemplateCmd),
    /// Fleet dashboard.
    Tui,
    /// Serve http://<name>.sandbox.svc/ for running sandboxes.
    #[command(subcommand)]
    Gateway(GatewayCmd),
}

#[derive(clap::Subcommand)]
enum GatewayCmd {
    /// Run the DNS + HTTP router (foreground).
    Serve {
        #[arg(long, default_value_t = 80)]
        port: u16,
    },
    /// One-time: supervise the gateway with launchd and resolve *.sandbox.svc via it (asks for admin rights if needed).
    Install,
    /// Remove the launchd service.
    Uninstall,
}

#[derive(clap::Subcommand)]
enum TemplateCmd {
    List,
    /// Build a template image (or `all`).
    Build { name: String },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cmd::parse() {
        Cmd::Run { file, dry_run: true } => {
            println!("{}", run::dry_run(&file)?);
            Ok(())
        }
        Cmd::Run { file, .. } => std::process::exit(run::run(&file).await?),
        Cmd::Ls => {
            for s in state::list() {
                println!("{}\t{}\tpid {}\t{}", s.name, s.image, s.pid, s.proxy);
            }
            Ok(())
        }
        Cmd::Stop { name } => state::stop(&name),
        Cmd::Template(TemplateCmd::List) => {
            print!("{}", run::template_list());
            Ok(())
        }
        Cmd::Template(TemplateCmd::Build { name }) => run::template_build(&name),
        Cmd::Tui => tui::run(),
        Cmd::Gateway(GatewayCmd::Serve { port }) => gateway::serve(port).await,
        Cmd::Gateway(GatewayCmd::Install) => gateway::install(),
        Cmd::Gateway(GatewayCmd::Uninstall) => gateway::uninstall(),
    }
}
