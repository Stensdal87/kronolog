//! Søger efter nye versioner på GitHub og installerer dem (#26).
//!
//! Søgningen kører i en tråd, så brugerfladen ikke venter på nettet. Er
//! programmet installeret med installeren på Windows, hentes den nye
//! `KronoLog-Setup-x.y.z.exe` og køres uden spørgsmål; ellers (bærbar .exe,
//! Linux) åbnes udgivelsessiden.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime};

use chrono::NaiveDate;
use eframe::egui;

const LATEST_API: &str = "https://api.github.com/repos/Stensdal87/kronolog/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/Stensdal87/kronolog/releases/latest";
/// Første automatiske søgning lidt efter opstart (og opvågning), så nettet er klar.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(15);
/// Derefter hver time, så programmer, der aldrig lukkes, også finder nye
/// versioner. Svaret er lille, og med ETag tæller et "uændret" ikke med i
/// GitHubs grænse (60 i timen pr. IP-adresse uden login).
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

/// En udgivelse på GitHub.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// F.eks. "0.11.0".
    pub version: String,
    /// Siden på GitHub med udgivelsen.
    pub page: String,
    /// Windows-installeren, hvis den er med.
    pub setup_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    Failed(String),
    /// GitHub afviste søgningen, fordi grænsen for forespørgsler fra netværket
    /// er nået. Klokkeslættet (t:mm), hvor den nulstilles, hvis GitHub sagde det.
    RateLimited(Option<String>),
}

/// Svaret fra GitHub.
#[derive(Debug, PartialEq)]
enum Fetched {
    /// 304: intet nyt siden sidst (samme ETag).
    NotModified,
    Release { etag: Option<String>, release: Release },
}

#[derive(Debug, PartialEq)]
enum CheckError {
    RateLimited(Option<String>),
    Other(String),
}

enum Message {
    Checked(Result<Fetched, CheckError>),
    Downloaded(Result<PathBuf, String>),
}

pub struct Updater {
    pub status: Status,
    /// Næste automatiske søgning. Et almindeligt ur (ikke `Instant`), så tiden,
    /// computeren sov, tæller med; ellers skred søgningen for hver nat.
    next_check: SystemTime,
    /// Søgningen blev startet fra indstillingerne; så vises fejl også.
    manual: bool,
    /// Banneret er lukket den dag; det kommer igen dagen efter.
    dismissed_on: Option<NaiveDate>,
    /// GitHubs ETag og udgivelsen fra sidste fulde svar, til betingede kald.
    etag: Option<String>,
    cached: Option<Release>,
    rx: Option<Receiver<Message>>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            status: Status::Idle,
            next_check: SystemTime::now() + FIRST_CHECK_AFTER,
            manual: false,
            dismissed_on: None,
            etag: None,
            cached: None,
            rx: None,
        }
    }

    /// Computeren er vågnet af dvale: søg snart, i stedet for at vente på timen.
    pub fn woke_up(&mut self) {
        self.next_check = self.next_check.min(SystemTime::now() + FIRST_CHECK_AFTER);
    }

    /// Er banneret lukket i dag?
    pub fn dismissed(&self, today: NaiveDate) -> bool {
        self.dismissed_on == Some(today)
    }

    pub fn dismiss(&mut self, today: NaiveDate) {
        self.dismissed_on = Some(today);
    }

    /// Vis banneret igen (fra bjælken eller systembakken).
    pub fn show_again(&mut self) {
        self.dismissed_on = None;
    }

    /// Kaldes hver frame. Starter automatiske søgninger og samler svar op.
    /// Giver stien til en hentet installer, som nu skal køres.
    pub fn poll(&mut self, ctx: &egui::Context, automatic: bool) -> Option<PathBuf> {
        if let Some(rx) = &self.rx
            && let Ok(message) = rx.try_recv()
        {
            self.rx = None;
            match message {
                Message::Checked(Ok(fetched)) => {
                    let release = match fetched {
                        Fetched::NotModified => self.cached.clone(),
                        Fetched::Release { etag, release } => {
                            self.etag = etag;
                            self.cached = Some(release.clone());
                            Some(release)
                        }
                    };
                    let release = release.filter(|r| is_newer(&r.version, env!("CARGO_PKG_VERSION")));
                    self.status = match release {
                        Some(release) => {
                            // En nyere version end den, banneret blev lukket for, vises med det samme.
                            if self.available() != Some(&release) {
                                self.dismissed_on = None;
                            }
                            Status::Available(release)
                        }
                        None => Status::UpToDate,
                    };
                }
                // En automatisk søgning uden net skal ikke forstyrre.
                Message::Checked(Err(e)) => {
                    self.status = match (self.manual, e) {
                        (false, _) => self.cached_status(),
                        (true, CheckError::RateLimited(reset)) => Status::RateLimited(reset),
                        (true, CheckError::Other(e)) => Status::Failed(e),
                    }
                }
                Message::Downloaded(Ok(path)) => return Some(path),
                Message::Downloaded(Err(e)) => self.status = Status::Failed(e),
            }
        }
        if automatic && self.rx.is_none() && !matches!(self.status, Status::Downloading(_)) {
            match self.next_check.duration_since(SystemTime::now()) {
                Ok(wait) if !wait.is_zero() => ctx.request_repaint_after(wait.max(Duration::from_secs(1))),
                _ => self.check(ctx, false),
            }
        }
        None
    }

    /// Status efter en mislykket automatisk søgning: en fundet version står
    /// stadig, ellers ingenting.
    fn cached_status(&self) -> Status {
        match &self.status {
            Status::Available(r) => Status::Available(r.clone()),
            _ => Status::Idle,
        }
    }

    /// Spørg GitHub om den nyeste version.
    pub fn check(&mut self, ctx: &egui::Context, manual: bool) {
        if self.rx.is_some() {
            return;
        }
        self.manual = manual;
        self.next_check = SystemTime::now() + CHECK_EVERY;
        if manual || !matches!(self.status, Status::Available(_)) {
            self.status = Status::Checking;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        // Uden en gemt udgivelse kan et "uændret" ikke bruges; spørg så fuldt.
        let etag = self.cached.as_ref().and(self.etag.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Checked(fetch_latest(etag.as_deref())));
            ctx.request_repaint();
        });
    }

    /// Hent installeren til den nye version. Svaret kommer fra `poll`.
    pub fn download(&mut self, ctx: &egui::Context) {
        let Status::Available(release) = &self.status else { return };
        let Some(url) = release.setup_url.clone() else { return };
        let release = release.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        let target = std::env::temp_dir().join(format!("KronoLog-Setup-{}.exe", release.version));
        self.status = Status::Downloading(release);
        std::thread::spawn(move || {
            let result = download(&url, &target).map(|()| target);
            let _ = tx.send(Message::Downloaded(result));
            ctx.request_repaint();
        });
    }

    /// Den ledige nye version, hvis der er en.
    pub fn available(&self) -> Option<&Release> {
        match &self.status {
            Status::Available(r) | Status::Downloading(r) => Some(r),
            _ => None,
        }
    }
}

/// Kan opdateringen installeres direkte? Kun når programmet er installeret med
/// installeren (Inno Setup lægger `unins000.exe` ved siden af programmet).
pub fn can_install(release: &Release) -> bool {
    cfg!(windows)
        && release.setup_url.is_some()
        && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").exists())
}

/// Starter installeren stille. Den lukker ikke selv programmet; det skal afslutte
/// bagefter. `/AUTOUPDATE=1` får installeren til at starte programmet igen.
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/AUTOUPDATE=1"])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Åbner en side i browseren (eller en mappe).
pub fn open_page(url: &str) {
    crate::link::open_default(url);
}

/// `status_as_error`: om 4xx/5xx skal være en fejl. Søgningen slår det fra for
/// selv at kunne læse GitHubs svar om grænsen for forespørgsler.
fn agent(status_as_error: bool) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .http_status_as_error(status_as_error);
    // Windows: Windows' egen TLS og certifikatlager (se Cargo.toml).
    #[cfg(windows)]
    let config = config.tls_config(
        ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    config.build().new_agent()
}

/// Spørger GitHub. Med `etag` fra sidste svar er det et betinget kald: er
/// intet ændret, svarer GitHub 304 uden indhold, og det tæller ikke med i
/// grænsen for forespørgsler.
fn fetch_latest(etag: Option<&str>) -> Result<Fetched, CheckError> {
    let mut request = agent(false)
        .get(LATEST_API)
        .header("User-Agent", concat!("KronoLog/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json");
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request.call().map_err(|e| CheckError::Other(e.to_string()))?;
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let status = response.status().as_u16();
    if status == 304 {
        return Ok(Fetched::NotModified);
    }
    if let Some(error) = rate_limit_error(status, header("x-ratelimit-remaining"), header("x-ratelimit-reset")) {
        return Err(error);
    }
    if !(200..300).contains(&status) {
        return Err(CheckError::Other(format!("HTTP {status}")));
    }
    let etag = header("etag");
    let text = response.body_mut().read_to_string().map_err(|e| CheckError::Other(e.to_string()))?;
    let release = parse_release(&text).map_err(CheckError::Other)?;
    Ok(Fetched::Release { etag, release })
}

/// GitHub svarer 403 eller 429 med `x-ratelimit-remaining: 0`, når grænsen er
/// nået, og `x-ratelimit-reset` er, hvornår den nulstilles (sekunder siden 1970).
fn rate_limit_error(status: u16, remaining: Option<String>, reset: Option<String>) -> Option<CheckError> {
    let limited = status == 429 || (status == 403 && remaining.as_deref() == Some("0"));
    if !limited {
        return None;
    }
    let reset = reset
        .and_then(|s| s.trim().parse::<i64>().ok())
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string());
    Some(CheckError::RateLimited(reset))
}

fn parse_release(json: &str) -> Result<Release, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let tag = value["tag_name"].as_str().ok_or("tag_name mangler")?;
    let setup_url = value["assets"].as_array().and_then(|assets| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str()?;
            // Det gamle navn tages også, hvis en udgivelse kun har det.
            let setup = (name.starts_with("KronoLog-Setup-") || name.starts_with("TimeSnapper-Setup-")) && name.ends_with(".exe");
            setup.then(|| a["browser_download_url"].as_str().map(str::to_owned)).flatten()
        })
    });
    Ok(Release {
        version: tag.trim_start_matches('v').to_owned(),
        page: value["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_owned(),
        setup_url,
    })
}

fn download(url: &str, target: &std::path::Path) -> Result<(), String> {
    let mut response = agent(true)
        .get(url)
        .header("User-Agent", concat!("KronoLog/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| e.to_string())?;
    // Først til en midlertidig fil, så en afbrudt hentning ikke køres.
    let partial = target.with_extension("part");
    let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
    std::io::copy(&mut response.body_mut().as_reader(), &mut file).map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(&partial, target).map_err(|e| e.to_string())
}

/// "0.11.0" er nyere end "0.10.0" (tal for tal, ikke som tekst).
fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.split(['.', '-']).map_while(|p| p.parse().ok()).collect() };
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.11.0", "0.10.0"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("1.0.0", "0.10.3"));
        assert!(!is_newer("0.10.0", "0.10.0"));
        assert!(!is_newer("0.9.9", "0.10.0"));
    }

    #[test]
    fn rate_limit_is_recognized_from_github_headers() {
        let none = || None;
        assert_eq!(rate_limit_error(200, Some("0".into()), none()), None);
        // Et 403 af andre grunde er ikke grænsen.
        assert_eq!(rate_limit_error(403, Some("12".into()), none()), None);
        assert_eq!(rate_limit_error(403, Some("0".into()), Some("nonsens".into())), Some(CheckError::RateLimited(None)));
        assert_eq!(rate_limit_error(429, None, None), Some(CheckError::RateLimited(None)));
        let reset = chrono::Local::now() + chrono::Duration::minutes(20);
        let expected = reset.format("%H:%M").to_string();
        assert_eq!(
            rate_limit_error(403, Some("0".into()), Some(reset.timestamp().to_string())),
            Some(CheckError::RateLimited(Some(expected)))
        );
    }

    /// Spørger GitHub for alvor: `cargo test -- --ignored github_answers`.
    #[test]
    #[ignore = "bruger nettet"]
    fn github_answers_not_modified_with_the_etag() {
        let Ok(Fetched::Release { etag, release }) = fetch_latest(None) else { panic!("intet svar") };
        assert!(!release.version.is_empty());
        let etag = etag.expect("GitHub sender en ETag");
        assert_eq!(fetch_latest(Some(&etag)), Ok(Fetched::NotModified));
    }

    #[test]
    fn banner_closed_today_comes_back_tomorrow() {
        let mut updater = Updater::new();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        assert!(!updater.dismissed(today));
        updater.dismiss(today);
        assert!(updater.dismissed(today));
        assert!(!updater.dismissed(today.succ_opt().unwrap()));
    }

    #[test]
    fn reads_version_and_installer_from_github_answer() {
        let json = r#"{"tag_name":"v0.11.0","html_url":"https://github.com/x/releases/tag/v0.11.0","assets":[
            {"name":"KronoLog-0.11.0-linux-x86_64.tar.gz","browser_download_url":"https://x/linux.tar.gz"},
            {"name":"KronoLog-portable-0.11.0.exe","browser_download_url":"https://x/portable.exe"},
            {"name":"KronoLog-Setup-0.11.0.exe","browser_download_url":"https://x/setup.exe"}]}"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.11.0");
        assert_eq!(release.page, "https://github.com/x/releases/tag/v0.11.0");
        assert_eq!(release.setup_url.as_deref(), Some("https://x/setup.exe"));

        // En gammel udgivelse med det tidligere navn findes også.
        let old = r#"{"tag_name":"v0.14.0","assets":[{"name":"TimeSnapper-Setup-0.14.0.exe","browser_download_url":"https://x/old.exe"}]}"#;
        assert_eq!(parse_release(old).unwrap().setup_url.as_deref(), Some("https://x/old.exe"));
    }
}
