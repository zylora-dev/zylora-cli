use anyhow::Result;
use clap::Subcommand;
use tabled::{Table, Tabled};

use crate::output::OutputFormat;
use crate::templates;

#[derive(Debug, Subcommand)]
pub enum TemplatesCommand {
    /// List the built-in project templates.
    List,

    /// Show a template's GPUs and parameters.
    Show {
        /// Template id, e.g. `vllm`.
        id: String,
    },
}

#[derive(Tabled)]
struct Row {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Mode")]
    mode: String,
    #[tabled(rename = "Plan")]
    plan: &'static str,
    #[tabled(rename = "Tested on GPU")]
    tested: &'static str,
    #[tabled(rename = "Summary")]
    summary: String,
}

/// Container and Dockerfile functions are paid features.
fn plan_for(mode: &str) -> &'static str {
    if mode == "function" {
        "Free and up"
    } else {
        "Hacker and up"
    }
}

pub fn run(command: TemplatesCommand, format: OutputFormat) -> Result<()> {
    match command {
        TemplatesCommand::List => {
            let templates = templates::all()?;
            match format {
                OutputFormat::Table => {
                    let rows = templates.into_iter().map(|t| Row {
                        tested: if t.meta.gpu_tested { "yes" } else { "not yet" },
                        id: t.meta.id,
                        plan: plan_for(&t.meta.mode),
                        mode: t.meta.mode,
                        summary: t.meta.summary,
                    });
                    println!("{}", Table::new(rows));
                    println!("\nStart one with `zy init --template <ID>`.");
                }
                OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&templates)?),
                OutputFormat::Yaml => println!("{}", serde_yaml::to_string(&templates)?),
            }
        }
        TemplatesCommand::Show { id } => {
            let template = templates::find(&id)?;
            match format {
                OutputFormat::Table => {
                    println!("{} ({})", template.meta.title, template.meta.id);
                    println!("{}", template.meta.summary);
                    println!();
                    println!("Mode:    {}", template.meta.mode);
                    println!("Plan:    {}", plan_for(&template.meta.mode));
                    println!("GPUs:    {}", template.gpus.join(", "));
                    if !template.meta.gpu_tested {
                        println!("Status:  not yet tested on a real GPU");
                    }
                    if !template.params.is_empty() {
                        println!("\nParameters (change with --set name=value):");
                        for p in &template.params {
                            println!("  {:<14} {}", p.name, p.description);
                            println!("  {:<14} default: {}", "", p.default);
                        }
                    }
                }
                OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&template)?),
                OutputFormat::Yaml => println!("{}", serde_yaml::to_string(&template)?),
            }
        }
    }
    Ok(())
}
