use std::net::SocketAddr;

use anyhow::{Context, bail};
use bunsho::auth::Auth;
use bunsho::config::PublicUrl;
use bunsho::server;
use bunsho_core::tokens::{self, Scope};
use bunsho_core::{MIGRATOR, operator};
use clap::{Args, Parser, Subcommand, ValueEnum};
use makami::axum::TrustedProxies;
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    version,
    about = "Self-hosted knowledge base for users and their agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Log format: JSON for collectors, pretty for a terminal.
    #[arg(
        long,
        env = "BUNSHO_LOG_FORMAT",
        value_enum,
        default_value = "json",
        global = true
    )]
    log_format: LogFormat,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogFormat {
    Json,
    Pretty,
}

#[derive(Subcommand)]
enum Command {
    /// Apply pending database migrations.
    Migrate(Database),
    /// Manage the operator.
    #[command(subcommand)]
    Operator(OperatorCommand),
    /// Manage bearer tokens for agents.
    Token {
        #[arg(long, global = true, value_name = "username")]
        user: Option<String>,
        #[command(subcommand)]
        command: TokenCommand,
    },
    /// Serve the application over HTTP.
    Serve(Serve),
}

#[derive(Subcommand)]
enum OperatorCommand {
    /// Create the operator, asking for a password. Works only once.
    Init {
        /// 2 to 40 letters, digits, `.`, `_` or `-`; stored in lowercase.
        username: String,
        #[command(flatten)]
        database: Database,
    },
    #[command(about = "Reset the operator password and revoke all browser sessions")]
    ResetPassword {
        username: String,
        #[arg(long, help = "Read one line from stdin instead of prompting twice")]
        password_stdin: bool,
        #[command(flatten)]
        database: Database,
    },
}

fn prompt_password() -> anyhow::Result<String> {
    let password = rpassword::prompt_password("Password (12 characters or more): ")?;
    if password != rpassword::prompt_password("Repeat the password: ")? {
        bail!("the passwords do not match");
    }
    Ok(password)
}

#[derive(Subcommand)]
enum TokenCommand {
    /// Create a token and print it once.
    Create {
        #[arg(long)]
        name: String,
        #[arg(long, value_delimiter = ',', default_value = "read,write")]
        scopes: Vec<Scope>,
        #[arg(long, value_parser = clap::value_parser!(i32).range(1..))]
        expires_days: Option<i32>,
        #[command(flatten)]
        database: Database,
    },
    /// List tokens without their credentials.
    List(Database),
    /// Revoke a token immediately.
    Revoke {
        name_or_id: String,
        #[command(flatten)]
        database: Database,
    },
}

impl TokenCommand {
    async fn run(self, user: Option<&str>) -> anyhow::Result<()> {
        match self {
            Self::Create {
                name,
                scopes,
                expires_days,
                database,
            } => {
                let pool = database.connect().await?;
                let id = tokens::resolve_cli_user_id(&pool, user).await?;
                let created =
                    tokens::create_token_for(&pool, id, &name, &scopes, expires_days).await?;
                println!("{}", created.secret.expose());
            }
            Self::List(database) => {
                let pool = database.connect().await?;
                let id = tokens::resolve_cli_user_id(&pool, user).await?;
                let tokens = tokens::list_tokens_for(&pool, id).await?;
                println!("ID\tNAME\tSCOPES\tEXPIRES\tLAST USED\tREVOKED");
                for token in tokens {
                    let scopes = token
                        .scopes
                        .iter()
                        .map(Scope::as_str)
                        .collect::<Vec<_>>()
                        .join(",");
                    let [expires, used, revoked] =
                        [token.expires_at, token.last_used_at, token.revoked_at]
                            .map(|date| date.map_or_else(|| "-".to_owned(), |d| d.to_rfc3339()));
                    println!(
                        "{}\t{}\t{scopes}\t{expires}\t{used}\t{revoked}",
                        token.id, token.name
                    );
                }
            }
            Self::Revoke {
                name_or_id,
                database,
            } => {
                let pool = database.connect().await?;
                let id = tokens::resolve_cli_user_id(&pool, user).await?;
                tokens::revoke_token_for(&pool, id, &name_or_id).await?;
                println!("Token revoked.");
            }
        }
        Ok(())
    }
}

#[derive(Args)]
struct Database {
    /// PostgreSQL 19 connection URL.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

impl Database {
    async fn connect(&self) -> anyhow::Result<PgPool> {
        PgPool::connect(&self.database_url)
            .await
            .context("cannot connect to PostgreSQL")
    }
}

#[derive(Args)]
struct Serve {
    #[command(flatten)]
    database: Database,
    /// Address to listen on, such as 127.0.0.1:3000. Must be loopback for http://.
    #[arg(long, env = "BUNSHO_LISTEN")]
    listen: SocketAddr,
    /// URL browsers use. It must be https:// unless it is localhost.
    #[arg(long, env = "BUNSHO_PUBLIC_URL")]
    public_url: PublicUrl,
    /// Comma-separated proxies allowed to set X-Real-IP. Empty trusts none.
    #[arg(long, env = "BUNSHO_TRUSTED_PROXIES", default_value = "", value_parser = parse_proxies)]
    trusted_proxies: TrustedProxies,
}

fn parse_proxies(list: &str) -> Result<TrustedProxies, makami::axum::ProxyError> {
    TrustedProxies::parse(list, None)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if !matches!(cli.command, Command::Token { .. }) {
        init_logging(cli.log_format);
    }
    match cli.command {
        Command::Migrate(database) => {
            let pool = database.connect().await?;
            MIGRATOR.run(&pool).await.context("cannot migrate")?;
            tracing::info!("database schema is up to date");
        }
        Command::Operator(OperatorCommand::Init { username, database }) => {
            let pool = database.connect().await?;
            operator::check_can_init(&pool, &username).await?;
            let password = prompt_password()?;
            let username = operator::init(&pool, &username, &password).await?;
            println!("Operator `{username}` created.");
        }
        Command::Operator(OperatorCommand::ResetPassword {
            username,
            password_stdin,
            database,
        }) => {
            let pool = database.connect().await?;
            let password = if password_stdin {
                std::io::stdin()
                    .lines()
                    .next()
                    .context("expected a password on stdin")??
            } else {
                prompt_password()?
            };
            Auth::reset_password(&pool, &username, password).await?;
            println!("Password reset. All browser sessions revoked.");
        }
        Command::Token { command, user } => command.run(user.as_deref()).await?,
        Command::Serve(serve) => {
            serve
                .public_url
                .validate_listen(serve.listen)
                .map_err(anyhow::Error::msg)?;
            let pool = serve.database.connect().await?;
            let app = server::router(pool, &serve.public_url, serve.trusted_proxies)?;
            let listener = tokio::net::TcpListener::bind(serve.listen)
                .await
                .with_context(|| format!("cannot listen on {}", serve.listen))?;
            let shutdown = shutdown_signal()?;
            tracing::info!(url = serve.public_url.origin(), "bunsho is ready");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown)
            .await?;
        }
    }
    Ok(())
}

fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        #[cfg(unix)]
        let result = tokio::select! {
            _ = terminate.recv() => Ok(()),
            result = tokio::signal::ctrl_c() => result,
        };
        #[cfg(not(unix))]
        let result = tokio::signal::ctrl_c().await;
        if let Err(error) = result {
            tracing::error!(%error, "cannot listen for Ctrl-C");
        }
    })
}

fn init_logging(format: LogFormat) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let logs = tracing_subscriber::fmt().with_env_filter(filter);
    match format {
        LogFormat::Json => logs
            .json()
            .flatten_event(true)
            .with_current_span(false)
            .with_span_list(false)
            .init(),
        LogFormat::Pretty => logs.init(),
    }
}
