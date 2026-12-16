use super::common::RepoContext;
use crate::{
    api::webhook::Hooks,
    error::{GbError, Result},
    models::webhook::{valid_event, Config, Hook, HookSettings},
    output,
};
use clap::{Args, Subcommand};
use std::io::{IsTerminal, Read};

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
    View { id: i32 },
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
        #[arg(long,value_parser=["json","form"],default_value="json")]
        content_type: String,
        /// Permit GitBucket Web authentication
        #[arg(long, required = true)]
        web: bool,
        /// Confirm sending repository data to this destination
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Delete a repository webhook
    Delete {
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
    #[arg(long,value_parser=["json","form"])]
    content_type: Option<String>,
    /// Read a replacement signing secret from a file or - for stdin
    #[arg(long)]
    secret_file: Option<String>,
}

fn invalid(msg: &str) -> GbError {
    GbError::Other(msg.into())
}

fn input(path: &str) -> Result<String> {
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
    fn apply(self, hook: &mut HookSettings) -> Result<Option<String>> {
        if !self.event.is_empty() {
            hook.events = self.event.into_iter().collect();
        }
        if let Some(format) = self.content_type {
            hook.config.content_type = format;
        }
        self.secret_file.as_deref().map(input).transpose()
    }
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
            if url_file == "-" && secret_file.as_deref() == Some("-") {
                return Err(invalid("Only one webhook input can use stdin"));
            }
            let config = Config {
                url: input(&url_file)?,
                content_type,
            };
            let host = config.host()?;
            let secret = secret_file
                .as_deref()
                .map(input)
                .transpose()?
                .unwrap_or_default();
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
            if url_file == "-" && settings.secret_file.as_deref() == Some("-") {
                return Err(invalid("Only one webhook input can use stdin"));
            }
            let mut hook = HookSettings {
                events: ["push".into()].into(),
                config: Config {
                    url: input(&url_file)?,
                    content_type: "json".into(),
                },
            };
            let secret = settings.apply(&mut hook)?;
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
            let secret = settings.apply(&mut desired)?;
            if secret.is_none() && !clear_secret {
                if desired != original.settings {
                    return Err(invalid("GitBucket replaces the signing secret. Use --secret-file or --clear-secret."));
                }
                original
            } else {
                if hooks.view(id).await? != original {
                    return Err(invalid("Webhook changed before update"));
                }
                hooks.save(desired, secret, Some(id)).await?
            }
        }
        Command::Delete { id, yes } => {
            let hook = hooks.view(id).await?;
            if !yes {
                if !std::io::stdin().is_terminal()
                    || !std::io::stderr().is_terminal()
                    || output::suppress_stderr()
                {
                    return Err(invalid(
                        "Webhook deletion requires --yes in non-interactive mode",
                    ));
                }
                if !dialoguer::Confirm::new()
                    .with_prompt(format!(
                        "Delete webhook {id} on {}/{}?",
                        ctx.owner, ctx.repo
                    ))
                    .default(false)
                    .interact()
                    .map_err(|_| invalid("Confirmation failed"))?
                {
                    return Err(invalid("Deletion cancelled"));
                }
            }
            if hooks.view(id).await? != hook {
                return Err(invalid("Webhook changed before deletion"));
            }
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
        summary.content_type,
        summary.events.iter().cloned().collect::<Vec<_>>().join(",")
    );
}
