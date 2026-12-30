use anyhow::Result;
use clap::{Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use tabled::Tabled;

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Term {
    Day,
    Week,
    Month,
}

impl Term {
    fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ReservationsCommand {
    /// List your reserved GPUs.
    List,

    /// Reserve GPUs. The first period is charged from your credits at once.
    Create {
        /// GPU type, e.g. `l4`.
        #[arg(long)]
        gpu: String,

        /// How many GPUs.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=32))]
        count: u32,

        /// Length of one period.
        #[arg(long, value_enum, default_value = "day")]
        term: Term,

        /// End after the first period instead of renewing.
        #[arg(long)]
        no_renew: bool,
    },

    /// Change the number of GPUs or auto-renew.
    Update {
        /// Reservation id.
        id: String,

        /// New number of GPUs. Adding GPUs charges the rest of the current period.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=32))]
        count: Option<u32>,

        /// Turn auto-renew on or off.
        #[arg(long)]
        auto_renew: Option<bool>,
    },

    /// Run a function on a reservation's GPUs. They stay up for it, and runs on them are not
    /// billed again.
    Attach {
        /// Reservation id.
        id: String,

        /// Function name or id. It must use the reserved GPU type.
        function: String,
    },

    /// Detach the function from a reservation.
    Detach {
        /// Reservation id.
        id: String,
    },

    /// Cancel a reservation and release its GPUs at once.
    Cancel {
        /// Reservation id.
        id: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct Reservation {
    id: String,
    gpu_type: String,
    count: i64,
    term: String,
    status: String,
    auto_renew: bool,
    price_cents_per_period: i64,
    period_end: String,
    #[serde(default)]
    function_id: Option<String>,
}

#[derive(Deserialize)]
struct FunctionRef {
    id: String,
}

#[derive(Deserialize)]
struct ReservationList {
    data: Vec<Reservation>,
}

#[derive(Serialize, Tabled)]
struct Row {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "GPUs")]
    gpus: String,
    #[tabled(rename = "Status")]
    status: String,
    #[tabled(rename = "Price")]
    price: String,
    #[tabled(rename = "Period ends")]
    period_end: String,
    #[tabled(rename = "Renews")]
    renews: &'static str,
    #[tabled(rename = "Function")]
    function: String,
}

impl From<&Reservation> for Row {
    fn from(r: &Reservation) -> Self {
        Self {
            id: r.id.clone(),
            gpus: format!("{} x {}", r.count, r.gpu_type),
            status: r.status.clone(),
            price: format!("{} per {}", dollars(r.price_cents_per_period), r.term),
            period_end: r.period_end.clone(),
            renews: if r.status == "active" && r.auto_renew {
                "yes"
            } else {
                "no"
            },
            function: r.function_id.clone().unwrap_or_else(|| "-".to_string()),
        }
    }
}

/// Cents as dollars, without going through floating point.
fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}${}.{:02}", cents / 100, cents % 100)
}

/// Ids go into the URL path, so accept only what an id can contain.
fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(crate::error::CliError::Usage(format!(
            "'{id}' is not a reservation id (see `zy reservations list`)"
        ))
        .into());
    }
    Ok(())
}

/// Function names and ids go into the URL path.
fn check_function(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(crate::error::CliError::Usage(format!(
            "'{name}' is not a function name or id (see `zy functions list`)"
        ))
        .into());
    }
    Ok(())
}

fn confirm(yes: bool, prompt: &str) -> Result<bool> {
    crate::contract::confirm(yes, prompt, false)
}

fn show(reservation: &Reservation, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Table => {
            crate::output::print_list(&[Row::from(reservation)], format)?;
        }
        OutputFormat::Json => println!("{}", serde_json::to_string_pretty(reservation)?),
        OutputFormat::Yaml => println!("{}", serde_yaml::to_string(reservation)?),
    }
    Ok(())
}

pub async fn run(cmd: ReservationsCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        ReservationsCommand::List => {
            let list: ReservationList = client.get("/v1/reservations").await?;
            match format {
                OutputFormat::Table => {
                    let rows: Vec<Row> = list.data.iter().map(Row::from).collect();
                    crate::output::print_list(&rows, format)?;
                }
                OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&list.data)?),
                OutputFormat::Yaml => println!("{}", serde_yaml::to_string(&list.data)?),
            }
        }
        ReservationsCommand::Create {
            gpu,
            count,
            term,
            no_renew,
        } => {
            let prompt = format!(
                "Reserve {count} x {gpu} by the {}? The first {} is charged from your credits now",
                term.as_str(),
                term.as_str()
            );
            if !confirm(yes, &prompt)? {
                eprintln!("Cancelled. Nothing was reserved.");
                return Ok(());
            }
            let created: Reservation = client
                .post(
                    "/v1/reservations",
                    &serde_json::json!({
                        "gpu_type": gpu,
                        "count": count,
                        "term": term.as_str(),
                        "auto_renew": !no_renew,
                    }),
                )
                .await?;
            show(&created, format)?;
        }
        ReservationsCommand::Update {
            id,
            count,
            auto_renew,
        } => {
            check_id(&id)?;
            if count.is_none() && auto_renew.is_none() {
                return Err(crate::error::CliError::Usage(
                    "nothing to change: pass --count or --auto-renew".into(),
                )
                .into());
            }
            if count.is_some()
                && !confirm(yes, "Changing the GPU count changes what you pay. Go on?")?
            {
                eprintln!("Cancelled. Nothing was changed.");
                return Ok(());
            }
            let mut body = serde_json::Map::new();
            if let Some(count) = count {
                body.insert("count".into(), count.into());
            }
            if let Some(auto_renew) = auto_renew {
                body.insert("auto_renew".into(), auto_renew.into());
            }
            let updated: Reservation = client
                .patch(&format!("/v1/reservations/{id}"), &body)
                .await?;
            show(&updated, format)?;
        }
        ReservationsCommand::Attach { id, function } => {
            check_id(&id)?;
            check_function(&function)?;
            let found: FunctionRef = client.get(&format!("/v1/functions/{function}")).await?;
            let updated: Reservation = client
                .put(
                    &format!("/v1/reservations/{id}/function"),
                    &serde_json::json!({ "function_id": found.id }),
                )
                .await?;
            show(&updated, format)?;
        }
        ReservationsCommand::Detach { id } => {
            check_id(&id)?;
            let updated: Reservation = client
                .put(
                    &format!("/v1/reservations/{id}/function"),
                    &serde_json::json!({ "function_id": null }),
                )
                .await?;
            show(&updated, format)?;
        }
        ReservationsCommand::Cancel { id } => {
            check_id(&id)?;
            if !confirm(
                yes,
                "Cancel this reservation? The GPUs are released at once and the current day stays billed",
            )? {
                eprintln!("Kept.");
                return Ok(());
            }
            client.delete(&format!("/v1/reservations/{id}")).await?;
            crate::output::done(
                format,
                "Reservation cancelled.",
                serde_json::json!({ "cancelled": id }),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_formatted_without_floats() {
        assert_eq!(dollars(2_135), "$21.35");
        assert_eq!(dollars(5), "$0.05");
        assert_eq!(dollars(-100), "-$1.00");
    }

    #[test]
    fn only_id_characters_reach_the_url() {
        assert!(check_id("01a27ee5-f7f1-7e93-bacb-cf33c6236927").is_ok());
        assert!(check_id("../billing").is_err());
        assert!(check_id("").is_err());
        assert!(check_function("my-model_2").is_ok());
        assert!(check_function("a/../b").is_err());
    }
}
