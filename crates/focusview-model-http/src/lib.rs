//! Explicit model GET transport. No GUI, inference, catalog or startup work.
#[cfg(windows)]
mod native;
mod operation;
use focusview_models::{Manifest, Progress, Report, Status, Writer};
pub use operation::Download;
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, String>;
const JOB_TIMEOUT: Duration = Duration::from_secs(30 * 60);
#[cfg(test)]
mod tests;
fn check(cancel: &AtomicBool, deadline: Instant) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Model download cancelled; unfinished artifact discarded.".into())
    } else if Instant::now() >= deadline {
        Err("Model download exceeded its30-minute job limit.".into())
    } else {
        Ok(())
    }
}
fn url(text: &str) -> Result<url::Url> {
    if text.len() > 16384 || text.chars().any(char::is_control) {
        return Err("Invalid bounded HTTPS model URL.".into());
    }
    let u = url::Url::parse(text).map_err(|_| "Invalid HTTPS model URL")?;
    if u.scheme() != "https"
        || u.port_or_known_default() != Some(443)
        || !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
    {
        return Err(
            "Model transport requires HTTPS port 443 without credentials or fragments.".into(),
        );
    }
    let Some(url::Host::Domain(domain)) = u.host() else {
        return Err("Model transport requires a public HTTPS domain.".into());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    if host.is_empty()
        || labels.len() < 2
        || labels.iter().any(|l| l.is_empty())
        || host.parse::<std::net::IpAddr>().is_ok()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || labels.last().unwrap().bytes().all(|b| b.is_ascii_digit())
    {
        return Err("Model transport refuses local, internal or numeric hosts.".into());
    }
    Ok(u)
}
fn redirect(current: &url::Url, location: &str) -> Result<url::Url> {
    if location.len() > 16384 || location.chars().any(char::is_control) {
        return Err("Invalid bounded HTTPS redirect.".into());
    }
    let next = current
        .join(location)
        .map_err(|_| "Invalid model redirect")?;
    url(next.as_str())
}
fn validate(root: &std::path::Path, files: &[Manifest]) -> Result<()> {
    if !root.is_absolute() || files.is_empty() || files.len() > 32 {
        return Err("Download needs an absolute private root and1–32 pinned files.".into());
    }
    let mut names = std::collections::HashSet::new();
    let mut bytes = 0u64;
    for file in files {
        url(file.url())?;
        if !names.insert(file.name()) {
            return Err("Duplicate model download artifact.".into());
        }
        bytes = bytes
            .checked_add(file.bytes())
            .ok_or("Model bundle size overflow")?;
    }
    if bytes > 1024 * 1024 * 1024 {
        return Err("Model download set exceeds1GiB.".into());
    }
    Ok(())
}
struct Response {
    body: Box<dyn Read>,
    declared: Option<u64>,
}
trait Transport {
    fn open(
        &mut self,
        url: &url::Url,
        cancel: Arc<AtomicBool>,
        deadline: Instant,
    ) -> Result<Response>;
}
#[cfg(windows)]
use native::Http as Native;
#[cfg(not(windows))]
struct Native;
#[cfg(not(windows))]
impl Transport for Native {
    fn open(&mut self, _: &url::Url, _: Arc<AtomicBool>, _: Instant) -> Result<Response> {
        Err("HTTPS model transport requires Windows.".into())
    }
}
fn run<T: Transport>(
    root: PathBuf,
    files: &[Manifest],
    transport: &mut T,
    cancel: &Arc<AtomicBool>,
    progress: &Mutex<Progress>,
) -> Result<Report> {
    let deadline = Instant::now() + JOB_TIMEOUT;
    check(cancel, deadline)?;
    let mut writer = Writer::open(root)?;
    let mut result = Vec::with_capacity(files.len());
    for (i, file) in files.iter().enumerate() {
        check(cancel, deadline)?;
        if let Ok(mut p) = progress.lock() {
            *p = Progress {
                name: file.name().into(),
                index: i,
                files: files.len(),
                copied: 0,
                total: file.bytes(),
            };
        }
        if writer.verify(file, cancel)? != Status::Verified {
            let mut response = transport.open(&url(file.url())?, cancel.clone(), deadline)?;
            writer.install(
                file,
                &mut response.body,
                response.declared,
                cancel,
                |copied, total| {
                    if let Ok(mut p) = progress.lock() {
                        p.copied = copied;
                        p.total = total;
                    }
                },
            )?;
        }
        check(cancel, deadline)?;
        if writer.verify(file, cancel)? != Status::Verified {
            return Err("Downloaded model failed final verification.".into());
        }
        result.push((file.name().into(), Status::Verified));
    }
    Ok(Report { files: result })
}

fn run_package<T: Transport>(
    root: PathBuf,
    package: &focusview_model_package::Package,
    transport: &mut T,
    cancel: &Arc<AtomicBool>,
    progress: &Mutex<Progress>,
) -> Result<Report> {
    let deadline = Instant::now() + JOB_TIMEOUT;
    check(cancel, deadline)?;
    let mut writer = Writer::open(root)?;
    let mut warm = Vec::new();
    for pin in package.pins() {
        check(cancel, deadline)?;
        if writer.verify(pin, cancel)? == Status::Verified {
            warm.push((pin.name().into(), Status::Verified));
        }
    }
    if warm.len() == package.pins().count() {
        // A completed package retained by an interrupted final cleanup is owned
        // installer cache. Only its exact verified pin is eligible for cleanup.
        if writer.verify(package.archive(), cancel)? == Status::Verified {
            writer.remove(package.archive(), cancel)?;
        }
        return Ok(Report { files: warm });
    }
    let archive = package.archive();
    if let Ok(mut p) = progress.lock() {
        *p = Progress {
            name: archive.name().into(),
            index: 0,
            files: 1,
            copied: 0,
            total: archive.bytes(),
        };
    }
    if writer.verify(archive, cancel)? != Status::Verified {
        let mut response = transport.open(&url(archive.url())?, cancel.clone(), deadline)?;
        writer.install(
            archive,
            &mut response.body,
            response.declared,
            cancel,
            |copied, total| {
                if let Ok(mut p) = progress.lock() {
                    p.copied = copied;
                    p.total = total;
                }
            },
        )?;
    }
    check(cancel, deadline)?;
    let report = package.install(&mut writer, cancel, |index, pin, copied, total| {
        if let Ok(mut p) = progress.lock() {
            *p = Progress {
                name: pin.name().into(),
                index,
                files: package.pins().count(),
                copied,
                total,
            };
        }
    })?;
    check(cancel, deadline)?;
    writer.remove(archive, cancel)?;
    Ok(report)
}
