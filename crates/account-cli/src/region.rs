use super::computer::SessionClient;
use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum ComputeRegion {
    #[value(help = "The United States")]
    Us,
    #[value(help = "The EU or the UK")]
    Eu,
}

impl ComputeRegion {
    pub(super) fn parse(id: Option<&str>) -> Option<Self> {
        match id? {
            "us" => Some(Self::Us),
            "eu" => Some(Self::Eu),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Us => "us",
            Self::Eu => "eu",
        }
    }

    pub(super) fn flag(self) -> &'static str {
        match self {
            Self::Us => "--region us",
            Self::Eu => "--region eu",
        }
    }

    pub(super) fn place(self) -> &'static str {
        match self {
            Self::Us => "the United States",
            Self::Eu => "the EU or the UK",
        }
    }
}

pub(super) fn insist(
    agreed: Option<ComputeRegion>,
    runs_in: Option<ComputeRegion>,
    nothing: &str,
) -> Result<()> {
    match (agreed, runs_in) {
        (Some(agreed), Some(region)) if agreed != region => bail!(
            "{} agrees only to {}, and this computer runs in {}. {nothing}",
            agreed.flag(),
            agreed.place(),
            region.place()
        ),
        (Some(agreed), None) => bail!(
            "The service did not say where this computer runs, so {} cannot confirm {}. {nothing}",
            agreed.flag(),
            agreed.place()
        ),
        _ => Ok(()),
    }
}

struct Consent<'a> {
    given: Option<(ComputeRegion, &'static str)>,
    input: Option<&'a mut dyn io::BufRead>,
}

#[derive(Clone, Copy)]
enum ComputerRequest<'a> {
    Create { name: &'a str },
    Start { id: &'a str },
}

impl ComputerRequest<'_> {
    fn nothing(self) -> &'static str {
        match self {
            Self::Create { .. } => "Nothing was created.",
            Self::Start { .. } => "Nothing was started.",
        }
    }

    fn question(self) -> &'static str {
        match self {
            Self::Create { .. } => "Your code and files are processed there. Create it?",
            Self::Start { .. } => {
                "Your code and files are processed there, and it uses computer time while it runs. Start it?"
            }
        }
    }

    fn unconfirmed(self) -> String {
        match self {
            Self::Create { .. } => "The service did not confirm this computer, and it may already exist. Check `codewhale account computers list` before you create another.".to_string(),
            Self::Start { id } => format!(
                "The service did not confirm this start, and the computer may already be starting. Check `codewhale account computers show {id}` before you try again."
            ),
        }
    }
}

fn placement(listing: &Value, owner: &str, request: ComputerRequest<'_>) -> Result<ComputeRegion> {
    let nothing = request.nothing();
    let saved = match request {
        ComputerRequest::Create { .. } => None,
        ComputerRequest::Start { id } => {
            let computer = listing["computers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|computer| {
                    computer["id"].as_str() == Some(id)
                        && computer["ownerId"].as_str() == Some(owner)
                })
                .with_context(|| {
                    format!(
                        "This account has no computer {id}. {nothing} See yours with `codewhale account computers list`."
                    )
                })?;
            let region = ComputeRegion::parse(computer["computeRegion"].as_str());
            Some(region.with_context(|| {
                format!("The service did not say where this computer runs. {nothing}")
            })?)
        }
    };
    let offer = &listing["computeOffer"];
    if offer.is_null() {
        bail!("The service does not offer this account a cloud computer right now. {nothing}");
    }
    if offer["available"] == false {
        let reason = offer["reason"]
            .as_str()
            .and_then(safe_error_code)
            .map(|code| format!(" ({})", display_error_code(&code)))
            .unwrap_or_default();
        bail!("Cloud computers are not available on this account right now{reason}. {nothing}");
    }
    let offered = ComputeRegion::parse(offer["computeRegion"].as_str()).with_context(|| {
        format!("The service did not say where it runs cloud computers. {nothing}")
    })?;
    if let Some(saved) = saved
        && saved != offered
    {
        bail!(
            "This computer is in {}, and the service now runs computers only in {}, so it cannot start. {nothing} Create a new one with `codewhale account computers create NAME {}`.",
            saved.place(),
            offered.place(),
            offered.flag()
        );
    }
    Ok(offered)
}

fn agree<W: Write>(
    consent: Consent<'_>,
    region: ComputeRegion,
    request: ComputerRequest<'_>,
    out: &mut W,
) -> Result<bool> {
    let place = region.place();
    let nothing = request.nothing();
    match consent.given {
        Some((agreed, flag)) if agreed != region => bail!(
            "{flag} agrees only to {}, and this computer would run in {place}. {nothing} If you agree to {place}, use {} instead.",
            agreed.place(),
            region.flag()
        ),
        Some(_) => {
            writeln!(out, "This computer will run in {place}.")?;
            return Ok(false);
        }
        None => {}
    }
    let Some(input) = consent.input else {
        bail!(
            "This computer would run in {place}. {nothing} If you agree to that, add {}.",
            region.flag()
        );
    };
    write!(
        out,
        "This computer will run in {place}. {} [y/N] ",
        request.question()
    )?;
    out.flush()?;
    let mut answer = String::new();
    io::BufRead::read_line(&mut input.take(256), &mut answer)
        .context("failed to read the answer from the terminal")?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        bail!("{nothing}");
    }
    Ok(true)
}

fn send<T: CloudTransport>(
    account: &SessionClient<'_, '_, T>,
    request: ComputerRequest<'_>,
    region: ComputeRegion,
) -> Result<ComputerResponse> {
    let (path, mut body) = match request {
        ComputerRequest::Create { name } => ("/api/computers".to_string(), json!({ "name": name })),
        ComputerRequest::Start { id } => (format!("/api/computers/{id}/start"), json!({})),
    };
    body["computeRegionOptIn"] = json!(region.id());
    let token = account.access_token().context(request.nothing())?;
    let mut response = account.post_once(token.clone(), &path, &body);
    if matches!(&response, Ok(response) if response.status == 401) {
        response = match account.renewed_token(&token).context(request.nothing())? {
            Some(renewed) => account.post_once(renewed, &path, &body),
            None => Err(CloudTransportError::new(
                "The service refused this request but still accepts your sign-in",
                io::Error::other("HTTP 401"),
            )
            .into()),
        };
    }
    response
        .and_then(|response| read_reply(account, request, region, &response))
        .map_err(|err| {
            if outcome_unknown(&err) {
                err.context(request.unconfirmed())
            } else {
                err
            }
        })
}

fn read_reply<T: CloudTransport>(
    account: &SessionClient<'_, '_, T>,
    request: ComputerRequest<'_>,
    region: ComputeRegion,
    response: &CloudResponse,
) -> Result<ComputerResponse> {
    if !(200..300).contains(&response.status) {
        return Err(response_error(response));
    }
    let reply: ComputerResponse = serde_json::from_slice(&response.body).map_err(|source| {
        CloudTransportError::new("The Codewhale service returned an unreadable reply", source)
    })?;
    account.snapshot().map_err(|err| {
        CloudTransportError::new(
            "The reply came after the signed-in account changed",
            io::Error::other(err),
        )
    })?;
    let computer = &reply.computer;
    let problem = if computer.owner_id != account.account() {
        "it names a computer of another account".to_owned()
    } else if validate_computer_id(&computer.id).is_err() {
        "it does not name a valid computer".to_owned()
    } else if computer.runs_in() != Some(region) {
        "it names a different region".to_owned()
    } else if matches!(request, ComputerRequest::Create { .. })
        && !matches!(response.status, 200 | 201)
    {
        "it does not confirm the saved computer".to_owned()
    } else if let ComputerRequest::Start { id } = request {
        if computer.id != id {
            "it names a different computer".to_owned()
        } else if !reply.queued && (reply.started == Some(false) || computer.status != "running") {
            format!(
                "it does not say the computer started, its status is {}",
                printable(&computer.status)
            )
        } else if response.status == 202 && !reply.queued {
            "it does not confirm the queued start".to_owned()
        } else {
            return Ok(reply);
        }
    } else {
        return Ok(reply);
    };
    Err(CloudTransportError::new(
        "The reply does not confirm this request",
        io::Error::other(problem),
    )
    .into())
}

fn request_computer<T: CloudTransport, W: Write>(
    client: &CloudClient<'_, T>,
    out: &mut W,
    request: ComputerRequest<'_>,
    consent: Consent<'_>,
) -> Result<ComputerResponse> {
    let account = SessionClient::open(client)?;
    let current = || {
        let listing = account.computers().context(request.nothing())?;
        placement(&listing, account.account(), request)
    };
    let region = current()?;
    if agree(consent, region, request, out)? {
        let now = current()?;
        if now != region {
            bail!(
                "This computer would now run in {}, not {}. {} Run the command again to decide for the new place.",
                now.place(),
                region.place(),
                request.nothing()
            );
        }
    }
    if let ComputerRequest::Start { id } = request {
        writeln!(
            out,
            "Waiting for it to start, which can take several minutes. Stopping this command does not stop the computer. Check it with `codewhale account computers show {id}`."
        )?;
    }
    send(&account, request, region)
}

pub(super) fn create<T: CloudTransport, W: Write>(
    client: &CloudClient<'_, T>,
    out: &mut W,
    name: &str,
    region: Option<ComputeRegion>,
    eu_compute_opt_in: bool,
    input: Option<&mut dyn io::BufRead>,
) -> Result<()> {
    let name = validate_computer_name(name)?;
    let given = if eu_compute_opt_in {
        Some((ComputeRegion::Eu, "--eu-compute-opt-in"))
    } else {
        region.map(|region| (region, region.flag()))
    };
    let request = ComputerRequest::Create { name: &name };
    let reply = request_computer(client, out, request, Consent { given, input })?;
    write_computer(out, &reply.computer)?;
    writeln!(
        out,
        "Saved Computer identity; compute is allocated when you start it."
    )?;
    Ok(())
}

pub(super) fn start<T: CloudTransport, W: Write>(
    client: &CloudClient<'_, T>,
    out: &mut W,
    id: &str,
    region: Option<ComputeRegion>,
    input: Option<&mut dyn io::BufRead>,
) -> Result<()> {
    let id = validate_computer_id(id)?;
    let given = region.map(|region| (region, region.flag()));
    let request = ComputerRequest::Start { id };
    let reply = request_computer(client, out, request, Consent { given, input })?;
    if reply.queued {
        writeln!(out, "Computer start queued.")?;
        if !reply.computer.start_queue_reason.is_empty() {
            writeln!(
                out,
                "Reason: {}",
                printable(&reply.computer.start_queue_reason)
            )?;
        }
    }
    write_computer(out, &reply.computer)
}

pub(super) fn refuse_us_offer(listing: &Value, command: &str, check: &str) -> Result<()> {
    let offered = ComputeRegion::parse(listing["computeOffer"]["computeRegion"].as_str());
    if offered == Some(ComputeRegion::Us) {
        bail!(
            "{command} can only run in the EU or the UK, and this account's cloud computers now run in the United States, so this request was not sent. If you sent it before that change, check it with `{check}`. For a new task, use `codewhale dispatch \"your task\"` on a running cloud computer."
        );
    }
    Ok(())
}
