//! Rolling desktop beta, the same idea as the Android `beta-latest` channel.
//!
//! CI publishes a prerelease tagged `desktop-beta-latest` (see
//! `.github/workflows/desktop-beta.yml`) whose notes are `Commit: <sha>` and whose
//! assets are the Linux x86_64 binary plus a `.sha256` file. A build stamped in CI
//! compares that sha with its own. A local build is `dev` / time `0` and does not
//! compare: the settings row says so.
//!
//! The check and the download run on a background thread. The UI only reads
//! [`Updater::state`] and is woken when it changes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// GitHub release the desktop beta is published as.
pub const TAG: &str = "desktop-beta-latest";
pub const RELEASE_URL: &str = "https://api.github.com/repos/MiguelSalmeron/ytm-rs/releases/tags/desktop-beta-latest";
pub const RELEASE_PAGE: &str = "https://github.com/MiguelSalmeron/ytm-rs/releases/tag/desktop-beta-latest";
/// Asset names the workflow uploads. The app looks for these exact names.
pub const BINARY_NAME: &str = "ytm-rs-linux-x86_64";
pub const SHA_NAME: &str = "ytm-rs-linux-x86_64.sha256";
/// What [`git_sha`] is when the binary was not stamped by CI.
pub const LOCAL_SHA: &str = "dev";
/// Automatic checks, including the one at startup, wait at least this long.
pub const CHECK_INTERVAL_MS: u64 = 12 * 60 * 60 * 1000;

/// `GIT_SHA` from the CI build, or `"dev"` for a build made outside CI.
pub fn git_sha() -> &'static str {
    env!("GIT_SHA")
}

/// `BUILD_TIME_MS` from the CI build, or `0` outside CI.
pub fn build_time_ms() -> u64 {
    env!("BUILD_TIME_MS").parse().unwrap_or(0)
}

/// A build that was not stamped. The updater does not compare it with the release.
pub fn local_build(sha: &str) -> bool {
    sha.trim().eq_ignore_ascii_case(LOCAL_SHA)
}

/// The first 7 characters, for the settings row. Hex shas are ASCII.
pub fn short_sha(sha: &str) -> &str {
    let s = sha.trim();
    s.get(..7).unwrap_or(s)
}

/// This process can put the downloaded binary in its own place. The rolling release
/// only carries a Linux x86_64 executable.
pub fn can_replace() -> bool {
    cfg!(all(target_os = "linux", target_arch = "x86_64"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub digest: Option<String>,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub commit_sha: String,
    pub published_at_ms: u64,
    pub binary: Option<Asset>,
    pub sha256_file: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BetaState {
    Idle,
    /// Local build: nothing to compare.
    Local,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { percent: u8 },
    /// The new binary is already in place. The UI offers a restart.
    Ready,
    /// `release` is set when a download failed and can be tried again.
    Error { message: String, release: Option<Release> },
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<BetaState>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// An automatic check found an update. The UI toasts once, then clears this.
    toast: Arc<AtomicBool>,
    /// Unix milliseconds when the last check finished. The UI persists it.
    finished_ms: Arc<Mutex<Option<u64>>>,
}

impl Updater {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let initial = if local_build(git_sha()) { BetaState::Local } else { BetaState::Idle };
        Self {
            state: Arc::new(Mutex::new(initial)),
            wake: Arc::new(wake),
            toast: Arc::new(AtomicBool::new(false)),
            finished_ms: Arc::new(Mutex::new(None)),
        }
    }

    pub fn state(&self) -> BetaState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `Some` once, after a check finishes, so the UI can remember it.
    pub fn take_finished_ms(&self) -> Option<u64> {
        self.finished_ms.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// `true` once, when an automatic check should toast.
    pub fn take_toast(&self) -> bool {
        self.toast.swap(false, Relaxed)
    }

    /// Look up `desktop-beta-latest`. A local build records [`BetaState::Local`] and
    /// does not call GitHub. `automatic` is only used to decide the toast.
    pub fn check(&self, automatic: bool) {
        if local_build(git_sha()) {
            self.set(BetaState::Local);
            return;
        }
        if matches!(self.state(), BetaState::Checking | BetaState::Downloading { .. } | BetaState::Ready) {
            return;
        }
        self.set(BetaState::Checking);
        let this = self.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => return this.fail(short_error(&anyhow::Error::from(e)), None),
            };
            match rt.block_on(this.fetch()) {
                Ok(state) => {
                    let toast = automatic && matches!(state, BetaState::Available(_));
                    this.finish(state, toast);
                }
                Err(e) => {
                    log::warn!("desktop beta: {e:#}");
                    this.fail(short_error(&e), None);
                }
            }
        });
    }

    /// Download the Linux binary, check its SHA-256, and replace this executable.
    pub fn download(&self) {
        if !can_replace() {
            return;
        }
        let release = match self.state() {
            BetaState::Available(release) | BetaState::Error { release: Some(release), .. } => release,
            _ => return,
        };
        let Some(binary) = release.binary.clone() else {
            self.fail("the release has no Linux binary".to_owned(), Some(release));
            return;
        };
        if binary.url.is_empty() {
            self.fail("the release binary has no URL".to_owned(), Some(release));
            return;
        }
        self.set(BetaState::Downloading { percent: 0 });
        let this = self.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => return this.fail(short_error(&anyhow::Error::from(e)), Some(release)),
            };
            match rt.block_on(this.install(&release, &binary)) {
                Ok(()) => {
                    log::info!("desktop beta: replaced the running binary");
                    this.set(BetaState::Ready);
                }
                Err(e) => {
                    log::warn!("desktop beta install: {e:#}");
                    this.fail(short_error(&e), Some(release));
                }
            }
        });
    }

    fn finish(&self, state: BetaState, toast: bool) {
        *self.finished_ms.lock().unwrap_or_else(|e| e.into_inner()) = Some(crate::unix_ms());
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
        if toast {
            self.toast.store(true, Relaxed);
        }
        (self.wake)();
    }

    fn fail(&self, message: String, release: Option<Release>) {
        *self.finished_ms.lock().unwrap_or_else(|e| e.into_inner()) = Some(crate::unix_ms());
        self.set(BetaState::Error { message, release });
    }

    fn set(&self, state: BetaState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
        (self.wake)();
    }

    async fn fetch(&self) -> anyhow::Result<BetaState> {
        let http = http_client()?;
        let body = crate::update::github_api(&http, &release_url()).await?.text().await?;
        let release = parse_release(&body).map_err(|e| anyhow::anyhow!(e))?;
        let available = is_update_available(git_sha(), build_time_ms(), &release.commit_sha, release.published_at_ms, true);
        log::info!(
            "desktop beta: remote {} local {} available {available}",
            short_sha(&release.commit_sha),
            short_sha(git_sha())
        );
        if available { Ok(BetaState::Available(release)) } else { Ok(BetaState::UpToDate) }
    }

    async fn install(&self, release: &Release, binary: &Asset) -> anyhow::Result<()> {
        let http = http_client()?;
        let path = std::env::temp_dir().join(format!("ytm-rs-beta-{}-{BINARY_NAME}", std::process::id()));
        let part = PathBuf::from(format!("{}.part", path.display()));
        let mut scratch = Scratch(part.clone());
        download_file(&http, &binary.url, &part, binary.size, |percent| {
            self.set(BetaState::Downloading { percent });
        })
        .await?;
        std::fs::rename(&part, &path)?;
        scratch.0 = path.clone();

        let file_text = match &release.sha256_file {
            Some(asset) if !asset.url.is_empty() => match download_text(&http, &asset.url).await {
                Ok(text) => Some(text),
                Err(e) => {
                    log::warn!("desktop beta: sha256 file: {e:#}");
                    None
                }
            },
            _ => None,
        };
        let expected = expected_sha256(file_text.as_deref(), binary.digest.as_deref()).map_err(|e| anyhow::anyhow!(e))?;
        let got = file_sha256(&path)?;
        if !got.eq_ignore_ascii_case(&expected) {
            anyhow::bail!("SHA-256 is {got}, not {expected}");
        }
        swap_exe(&path)?;
        Ok(())
    }
}

/// Deletes the download when the install ends, including when it fails.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn release_url() -> String {
    std::env::var("YTM_DESKTOP_BETA_URL").ok().map(|u| u.trim().to_owned()).filter(|u| !u.is_empty()).unwrap_or_else(|| RELEASE_URL.to_owned())
}

fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(crate::proxy::apply(reqwest::Client::builder())
        .user_agent(concat!("ytm-rs/", env!("CARGO_PKG_VERSION"), " desktop-beta"))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()?)
}

async fn download_text(http: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let resp = http.get(url).timeout(Duration::from_secs(60)).send().await?.error_for_status()?;
    Ok(resp.text().await?)
}

async fn download_file(http: &reqwest::Client, url: &str, dest: &Path, size: u64, mut on_percent: impl FnMut(u8)) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut resp = http.get(url).timeout(Duration::from_secs(600)).send().await?.error_for_status()?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(dest)?);
    let (mut got, mut shown) = (0u64, 0u8);
    while let Some(chunk) = resp.chunk().await? {
        std::io::Write::write_all(&mut file, &chunk)?;
        got += chunk.len() as u64;
        let percent = (got * 100).checked_div(size).map_or(0, |p| p.min(100) as u8);
        if percent != shown {
            shown = percent;
            on_percent(percent);
        }
    }
    std::io::Write::flush(&mut file)?;
    file.get_ref().sync_all()?;
    drop(file);
    if size > 0 && got != size {
        anyhow::bail!("download incomplete ({got} of {size} bytes)");
    }
    Ok(())
}

fn swap_exe(path: &Path) -> anyhow::Result<()> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        // Copies `path` over the running executable and keeps the original mode.
        // The process keeps the old inode; a restart loads the file now at this path.
        self_replace::self_replace(path).map_err(|e| anyhow::anyhow!("couldn't replace the binary: {e}"))?;
        Ok(())
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = path;
        anyhow::bail!("only the Linux x86_64 build can replace itself");
    }
}

fn short_error(err: &anyhow::Error) -> String {
    let line = err.to_string();
    let line = line.lines().next().unwrap_or("error").trim();
    if line.chars().count() > 160 {
        format!("{}…", line.chars().take(157).collect::<String>())
    } else {
        line.to_owned()
    }
}

fn file_sha256(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Whether `release_sha` should replace `local_sha`. A `"dev"` build is never an update.
/// When the binary knows its build time, the release has to be strictly newer.
pub fn is_update_available(local_sha: &str, build_time_ms: u64, release_sha: &str, published_at_ms: u64, _automatic: bool) -> bool {
    let local = local_sha.trim();
    let remote = release_sha.trim();
    if remote.is_empty() || local_build(local) || sha_matches(local, remote) {
        return false;
    }
    if build_time_ms > 0 && published_at_ms <= build_time_ms {
        return false;
    }
    true
}

/// Full shas, or a short sha of at least 7 characters against the full one.
pub fn sha_matches(local: &str, remote: &str) -> bool {
    let a = local.trim().to_ascii_lowercase();
    let b = remote.trim().to_ascii_lowercase();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    a.len() >= 7 && b.len() >= 7 && (a.starts_with(&b) || b.starts_with(&a))
}

/// `sha256:<hex>` or 64 hex digits, lowercase. Anything else is refused.
pub fn normalize_sha256(digest: &str) -> Option<String> {
    let t = digest.trim();
    let hex = if t.len() >= 7 && t[..7].eq_ignore_ascii_case("sha256:") { t[7..].trim() } else { t };
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// A `sha256sum` line (`<hex>  name`), a raw hex line, or `sha256:<hex>`.
pub fn parse_sha256_text(text: &str) -> Option<String> {
    normalize_sha256(text.split_whitespace().next()?)
}

/// The hash to check the download against. The `.sha256` file wins; GitHub's asset
/// `digest` fills in when that file is missing. They must agree when both are present.
pub fn expected_sha256(file_text: Option<&str>, asset_digest: Option<&str>) -> Result<String, String> {
    let from_file = match file_text {
        Some(text) => Some(parse_sha256_text(text).ok_or_else(|| "sha256 file is not a SHA-256".to_owned())?),
        None => None,
    };
    let from_digest = asset_digest.and_then(normalize_sha256);
    match (from_file, from_digest) {
        (Some(file), Some(digest)) if file != digest => Err("sha256 file does not match the release digest".to_owned()),
        (Some(file), _) => Ok(file),
        (None, Some(digest)) => Ok(digest),
        (None, None) => Err("release has no sha256".to_owned()),
    }
}

pub fn parse_release(json: &str) -> Result<Release, String> {
    let root: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let tag = root.get("tag_name").and_then(|v| v.as_str()).unwrap_or(TAG).to_owned();
    let body = root.get("body").and_then(|v| v.as_str()).unwrap_or("");
    let published_at_ms = root
        .get("published_at")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| root.get("created_at").and_then(|v| v.as_str()))
        .and_then(parse_iso_ms)
        .unwrap_or(0);
    let target = root.get("target_commitish").and_then(|v| v.as_str()).unwrap_or("").trim();
    let commit_sha = if is_commit_sha(target) { target.to_owned() } else { commit_in_body(body).unwrap_or_default() };
    let (binary, sha256_file) = split_assets(root.get("assets").and_then(|v| v.as_array()).map(Vec::as_slice));
    Ok(Release { tag, commit_sha, published_at_ms, binary, sha256_file })
}

fn is_commit_sha(sha: &str) -> bool {
    (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit())
}

fn commit_in_body(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("commit:") {
        let after = from + rel + "commit:".len();
        let hex: String = body[after..].trim_start().chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        if is_commit_sha(&hex) {
            return Some(hex);
        }
        from = after;
    }
    None
}

fn split_assets(assets: Option<&[serde_json::Value]>) -> (Option<Asset>, Option<Asset>) {
    let mut binary = None;
    let mut sha_file = None;
    for asset in assets.into_iter().flatten() {
        let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let parsed = Asset {
            name: name.to_owned(),
            url: asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("").to_owned(),
            digest: asset.get("digest").and_then(|v| v.as_str()).filter(|s| !s.is_empty() && *s != "null").map(str::to_owned),
            size: asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
        };
        if name == BINARY_NAME {
            binary = Some(parsed);
        } else if name == SHA_NAME {
            sha_file = Some(parsed);
        }
    }
    (binary, sha_file)
}

/// `2026-12-14T18:00:00Z`, with optional fraction and a numeric offset.
pub fn parse_iso_ms(iso: &str) -> Option<u64> {
    let s = iso.trim();
    if s.len() < 20 || s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let year: i32 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    if !matches!(s.as_bytes().get(10), Some(b'T' | b't')) || s.as_bytes().get(13) != Some(&b':') || s.as_bytes().get(16) != Some(&b':') {
        return None;
    }
    let hour: u32 = s.get(11..13)?.parse().ok()?;
    let minute: u32 = s.get(14..16)?.parse().ok()?;
    let second: u32 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = &s[19..];
    let mut millis = 0u64;
    if let Some(stripped) = rest.strip_prefix('.') {
        let digits: String = stripped.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        let padded = format!("{digits:0<3}");
        millis = padded.get(..3)?.parse().ok()?;
        rest = &stripped[digits.len()..];
    }
    let offset_secs: i64 = if rest.eq_ignore_ascii_case("Z") {
        0
    } else if rest.starts_with('+') || rest.starts_with('-') {
        let sign: i64 = if rest.starts_with('+') { 1 } else { -1 };
        let off = &rest[1..];
        let (oh, om) = if off.len() >= 5 && off.as_bytes().get(2) == Some(&b':') {
            (off.get(0..2)?.parse::<i64>().ok()?, off.get(3..5)?.parse::<i64>().ok()?)
        } else if off.len() >= 4 {
            (off.get(0..2)?.parse::<i64>().ok()?, off.get(2..4)?.parse::<i64>().ok()?)
        } else {
            return None;
        };
        if !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };
    let days = days_from_civil(year, month as i32, day as i32);
    let secs = days * 86400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second) - offset_secs;
    secs.checked_mul(1000)?.checked_add(i64::try_from(millis).ok()?)?.try_into().ok()
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 (Howard Hinnant).
fn days_from_civil(mut year: i32, month: i32, day: i32) -> i64 {
    year -= i32::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = (year - era * 400) as u64;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) as u64 + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 + doe as i64 - 719468
}

#[cfg(test)]
mod tests {
    use super::{BINARY_NAME, SHA_NAME, build_time_ms, expected_sha256, file_sha256, git_sha, is_update_available, local_build, normalize_sha256, parse_iso_ms, parse_release, parse_sha256_text, sha_matches, short_sha};

    const FULL: &str = "abcdef0123456789abcdef0123456789abcdef01";
    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn release_json(target: &str, body: &str, assets: &str) -> String {
        format!(
            r#"{{
              "tag_name": "desktop-beta-latest",
              "target_commitish": "{target}",
              "published_at": "2026-12-14T18:00:00Z",
              "body": "{body}",
              "assets": {assets}
            }}"#
        )
    }

    #[test]
    fn parses_target_commit_asset_and_digest() {
        let json = release_json(
            FULL,
            "Rolling. Commit: ignored-when-target-is-sha",
            &format!(
                r#"[
                    {{"name": "{BINARY_NAME}", "browser_download_url": "https://example.test/ytm", "digest": "sha256:{DIGEST}", "size": 12345}},
                    {{"name": "{SHA_NAME}", "browser_download_url": "https://example.test/ytm.sha256", "size": 80}}
                ]"#
            ),
        );
        let release = parse_release(&json).unwrap();
        assert_eq!(release.tag, "desktop-beta-latest");
        assert_eq!(release.commit_sha, FULL);
        assert_eq!(release.published_at_ms, 1_797_271_200_000);
        let binary = release.binary.unwrap();
        assert_eq!(binary.name, BINARY_NAME);
        assert_eq!(binary.url, "https://example.test/ytm");
        assert_eq!(binary.size, 12345);
        assert!(binary.digest.unwrap().starts_with("sha256:"));
        assert_eq!(release.sha256_file.unwrap().name, SHA_NAME);
    }

    #[test]
    fn falls_back_to_the_commit_line_when_the_target_is_a_branch() {
        let json = release_json("main", "Rolling desktop beta. Commit: deadbeefcafebabe", "[]");
        let release = parse_release(&json).unwrap();
        assert_eq!(release.commit_sha, "deadbeefcafebabe");
        assert!(release.binary.is_none());
        assert!(release.sha256_file.is_none());
    }

    #[test]
    fn a_release_without_a_commit_has_an_empty_sha() {
        let release = parse_release(&release_json("main", "no sha here", "[]")).unwrap();
        assert!(release.commit_sha.is_empty());
        assert!(parse_release("{").is_err());
    }

    #[test]
    fn sha_comparison_accepts_the_full_sha_and_a_prefix() {
        assert!(sha_matches(FULL, FULL));
        assert!(sha_matches("ABCDEF0123456789", FULL));
        assert!(sha_matches(FULL, &FULL[..7]));
        assert!(sha_matches(&FULL[..7], FULL));
        assert!(!sha_matches(FULL, "abcdef1dead"));
        assert!(!sha_matches("abc", FULL));
        assert!(!sha_matches("", FULL));
        assert!(!sha_matches(FULL, ""));
        assert!(!sha_matches("  ", "deadbeef"));
    }

    #[test]
    fn a_different_newer_sha_is_an_update_and_dev_is_not() {
        let newer = 1_797_271_200_000;
        assert!(is_update_available(FULL, newer - 1, "deadbeefcafebabe", newer, true));
        assert!(!is_update_available(FULL, newer, FULL, newer + 10_000, true));
        assert!(!is_update_available(&FULL[..7], 0, FULL, newer, false));
        assert!(!is_update_available("dev", 0, FULL, newer, true));
        assert!(!is_update_available("DEV", 0, FULL, newer, false));
        assert!(!is_update_available(FULL, newer, "deadbeefcafebabe", newer, true));
        assert!(!is_update_available(FULL, newer, "deadbeefcafebabe", newer - 1, true));
        assert!(!is_update_available(FULL, 0, "", newer, true));
        assert!(local_build("dev"));
        assert!(local_build(" Dev "));
        assert!(!local_build(FULL));
    }

    #[test]
    fn sha256_file_and_digest_normalize_and_must_agree() {
        assert_eq!(normalize_sha256(&format!("sha256:{DIGEST}")).as_deref(), Some(DIGEST));
        assert_eq!(normalize_sha256(&DIGEST.to_ascii_uppercase()).as_deref(), Some(DIGEST));
        assert!(normalize_sha256("md5:abc").is_none());
        assert!(normalize_sha256(&DIGEST[..63]).is_none());
        let line = format!("{DIGEST}  {BINARY_NAME}\n");
        assert_eq!(parse_sha256_text(&line).as_deref(), Some(DIGEST));
        assert_eq!(expected_sha256(Some(&line), Some(&format!("SHA256:{DIGEST}"))).unwrap(), DIGEST);
        assert_eq!(expected_sha256(None, Some(&format!("sha256:{DIGEST}"))).unwrap(), DIGEST);
        assert!(expected_sha256(Some("nope"), None).is_err());
        assert!(expected_sha256(None, None).is_err());
        assert!(expected_sha256(Some(&line), Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).is_err());
    }

    #[test]
    fn iso_timestamps_are_unix_milliseconds() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("2026-12-14T18:00:00Z"), Some(1_797_271_200_000));
        assert_eq!(parse_iso_ms("2026-12-14T18:00:00.5Z"), Some(1_797_271_200_500));
        assert_eq!(parse_iso_ms("2026-12-14T19:00:00+01:00"), Some(1_797_271_200_000));
        assert_eq!(parse_iso_ms("2024-02-29T00:00:00Z"), parse_iso_ms("2024-03-01T00:00:00Z").map(|ms| ms - 86_400_000));
        assert!(parse_iso_ms("2026-02-31T00:00:00Z").is_none());
        assert!(parse_iso_ms("not a date").is_none());
    }

    #[test]
    fn a_file_hashes_to_its_sha256() {
        let path = std::env::temp_dir().join(format!("ytm-rs-beta-hash-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let got = file_sha256(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(got, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn this_build_reports_a_short_sha() {
        // Outside CI, build.rs stamps dev and 0. CI stamps a real sha and a time.
        if local_build(git_sha()) {
            assert_eq!(git_sha(), "dev");
            assert_eq!(build_time_ms(), 0);
            assert_eq!(short_sha(git_sha()), "dev");
        } else {
            assert!(is_commit_sha(git_sha()));
            assert!(build_time_ms() > 0);
            assert_eq!(short_sha(git_sha()).len(), 7);
        }
    }

    use super::is_commit_sha;
}
