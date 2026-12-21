use super::common::RepoContext;
use crate::{
    api::webhook::Hooks,
    error::{GbError, Result},
    models::webhook::{valid_event, Config, ContentType, Hook, HookSettings},
    output,
};
use clap::{Args, Subcommand};
use std::io::Read;

impl clap::ValueEnum for ContentType {
    fn value_variants<'a>() -> &'a [Self] {
        Self::SUPPORTED
    }

    fn to_possible_value(&self) -> Option<clap::builder::PossibleValue> {
        (*self != Self::Unsupported).then(|| clap::builder::PossibleValue::new(self.as_str()))
    }
}

#[derive(Args)]
pub struct WebhookArgs {
    #[command(subcommand)]
    command: Command,
    /// Output sanitized settings as JSON
    #[arg(long, global = true)]
    json: bool,
}
#[derive(Subcommand)]
enum Command {
    /// List webhook destinations by host
    List,
    /// Show a repository webhook
    View {
        /// Webhook ID from gb webhook list
        id: i32,
    },
    /// Create a webhook (defaults to push and JSON)
    Create {
        /// Read the destination URL from a file or - for stdin
        #[arg(long)]
        url_file: String,
        #[command(flatten)]
        settings: Settings,
    },
    /// Replace settings. Supply the secret again or explicitly clear it
    Edit {
        /// Webhook ID from gb webhook list
        id: i32,
        #[command(flatten)]
        settings: Settings,
        /// Remove the signing secret
        #[arg(long, conflicts_with = "secret_file")]
        clear_secret: bool,
    },
    /// Send a sample push with repository and commit data to an explicit URL
    Test {
        /// Read the destination URL from a file or - for stdin
        #[arg(long)]
        url_file: String,
        /// Read the signing secret from a file or - (defaults to empty)
        #[arg(long)]
        secret_file: Option<String>,
        /// Encoding for the test payload
        #[arg(long, value_enum, default_value_t = ContentType::Json)]
        content_type: ContentType,
        /// Permit GitBucket Web authentication
        #[arg(long, required = true)]
        web: bool,
        /// Confirm sending repository data to this destination
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Delete a repository webhook
    Delete {
        /// Webhook ID from gb webhook list
        id: i32,
        /// Skip interactive confirmation
        #[arg(long)]
        yes: bool,
    },
}
#[derive(Args)]
struct Settings {
    /// Replace the event set, repeat or separate with commas
    #[arg(long, value_delimiter = ',')]
    event: Vec<String>,
    /// Encoding for webhook payloads
    #[arg(long, value_enum)]
    content_type: Option<ContentType>,
    /// Read a replacement signing secret from a file or - for stdin
    #[arg(long)]
    secret_file: Option<String>,
}

fn invalid(msg: &str) -> GbError {
    GbError::Other(msg.into())
}

async fn input(path: String) -> Result<String> {
    crate::cancel::input(move || read_input(&path)).await
}

async fn url_input(path: String, secret: Option<&str>) -> Result<String> {
    if path == "-" && secret == Some("-") {
        return Err(invalid("Only one webhook input can use stdin"));
    }
    input(path).await
}

async fn secret_input(path: Option<String>) -> Result<Option<String>> {
    match path {
        Some(path) => input(path).await.map(Some),
        None => Ok(None),
    }
}

fn read_input(path: &str) -> Result<String> {
    let failure = || invalid("Expected a single non-empty line of webhook input");
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path).map_err(|_| failure())?)
    };
    let mut value = String::new();
    reader
        .take(65537)
        .read_to_string(&mut value)
        .map_err(|_| failure())?;
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    if value.trim().is_empty() || value.len() > 65534 || value.contains(['\n', '\r', '\0']) {
        return Err(failure());
    }
    Ok(value)
}

impl Settings {
    fn validate(&self) -> Result<()> {
        if self.event.iter().any(|e| !valid_event(e)) {
            return Err(invalid("Unsupported webhook event"));
        }
        Ok(())
    }
    async fn apply(self, hook: &mut HookSettings) -> Result<Option<String>> {
        if !self.event.is_empty() {
            hook.events = self.event.into_iter().collect();
        }
        if let Some(format) = self.content_type {
            hook.config.content_type = format;
        }
        secret_input(self.secret_file).await
    }
}

async fn ensure_unchanged(hooks: &Hooks<'_>, original: &Hook, changed: &str) -> Result<()> {
    if hooks.view(original.id).await? != *original {
        return Err(invalid(changed));
    }
    Ok(())
}

pub async fn run(
    args: WebhookArgs,
    host: &Option<String>,
    repo: &Option<String>,
    profile: &Option<String>,
) -> Result<()> {
    let ctx = RepoContext::resolve(host, repo, profile)?;
    let hooks = Hooks {
        client: &ctx.client,
        path: format!("/repos/{}/{}/hooks", ctx.owner, ctx.repo),
    };
    let single = match args.command {
        Command::Test {
            url_file,
            secret_file,
            content_type,
            web: true,
            yes: true,
        } => {
            let config = Config {
                url: url_input(url_file, secret_file.as_deref()).await?,
                content_type,
            };
            let host = config.host()?;
            let secret = secret_input(secret_file).await?.unwrap_or_default();
            let session =
                super::common::create_web_session(&ctx.client, &ctx.hostname, profile).await?;
            let status = session
                .test_webhook(&ctx.owner, &ctx.repo, &config, &secret)
                .await?;
            if !(200..300).contains(&status) {
                return Err(GbError::Other(format!(
                    "Webhook test to {host} returned HTTP {status}"
                )));
            }
            if args.json {
                return output::print_json(
                    &serde_json::json!({"host":host,"status":status,"test":true}),
                );
            }
            println!("Webhook test to {host} returned HTTP {status}");
            return Ok(());
        }
        Command::Test { .. } => return Err(invalid("Webhook test requires --web and --yes")),
        Command::List => {
            let all = hooks.list().await?;
            let summaries = all.iter().map(Hook::summary).collect::<Result<Vec<_>>>()?;
            if args.json {
                return output::print_json(&summaries);
            }
            for summary in summaries {
                print_summary(summary)
            }
            return Ok(());
        }
        Command::View { id } => hooks.view(id).await?,
        Command::Create { url_file, settings } => {
            settings.validate()?;
            let mut hook = HookSettings {
                events: ["push".into()].into(),
                config: Config {
                    url: url_input(url_file, settings.secret_file.as_deref()).await?,
                    content_type: ContentType::Json,
                },
            };
            let secret = settings.apply(&mut hook).await?;
            hooks.save(hook, secret, None).await?
        }
        Command::Edit {
            id,
            settings,
            clear_secret,
        } => {
            settings.validate()?;
            let original = hooks.view(id).await?;
            let mut desired = original.settings.clone();
            let secret = settings.apply(&mut desired).await?;
            if secret.is_none() && !clear_secret {
                if desired != original.settings {
                    return Err(invalid("GitBucket replaces the signing secret. Use --secret-file or --clear-secret."));
                }
                original
            } else {
                ensure_unchanged(&hooks, &original, "Webhook changed before update").await?;
                hooks.save(desired, secret, Some(id)).await?
            }
        }
        Command::Delete { id, yes } => {
            let hook = hooks.view(id).await?;
            if !yes {
                let prompt = format!("Delete webhook {id} on {}/{}?", ctx.owner, ctx.repo);
                if !crate::cancel::prompt(move || {
                    dialoguer::Confirm::new()
                        .with_prompt(prompt)
                        .default(false)
                        .interact()
                })
                .await?
                {
                    return Err(invalid("Deletion cancelled"));
                }
            }
            ensure_unchanged(&hooks, &hook, "Webhook changed before deletion").await?;
            hooks.delete(id).await?;
            if args.json {
                return output::print_json(&serde_json::json!({"id":id,"deleted":true}));
            }
            println!("Deleted webhook {id}");
            return Ok(());
        }
    };
    let summary = single.summary()?;
    if args.json {
        return output::print_json(&summary);
    }
    print_summary(summary);
    Ok(())
}

fn print_summary(summary: crate::models::webhook::Summary<'_>) {
    println!(
        "{}\t{}\t{}\t{}",
        summary.id,
        summary.host,
        summary.content_type.as_str(),
        summary.events.iter().cloned().collect::<Vec<_>>().join(",")
    );
}
