use crate::{Album, Catalog, Entry, Limits, MediaPolicy, Query, Result, Store, View, path_key};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::thread::{self, JoinHandle};

pub enum Command {
    /// Frozen photo paths from the whole saved snapshot, independent of GUI paging.
    PhotoPaths(usize),
    /// Whole saved photo identities; optional filters ignore search text and paging.
    PhotoStamps(Option<Query>),
    Query(Query),
    RebuildRoot(PathBuf),
    ReconcileRoot(PathBuf),
    /// Bounded settled notification paths; overflow/registration still rebuild roots.
    ReconcilePaths {
        root: PathBuf,
        paths: Vec<PathBuf>,
    },
    EnrichMetadata(Vec<PathBuf>),
    /// Enabling only records consent; it never opens a photo. False also forgets
    /// every location record in the current catalog, without changing sources.
    SetPlaces(bool),
    EnrichPlaces(Vec<PathBuf>),
    /// Explicit whole saved-photo operation; one clone and atomic publication.
    EnrichAllPlaces,
    FindDuplicates(Query, crate::DuplicateOptions),
    RemoveRoot(PathBuf),
    SetRating(PathBuf, u8),
    SetSelectedRatings(Vec<PathBuf>, u8),
    SetTags(PathBuf, Vec<String>),
    CreateAlbum(String),
    CreateSelectedAlbum(String, Vec<PathBuf>),
    AddToAlbum(u64, PathBuf),
    RemoveFromAlbum(u64, PathBuf),
    RemoveAlbum(u64),
}
pub enum Event {
    Ready(View),
    PhotoPaths {
        generation: u64,
        paths: Vec<PathBuf>,
    },
    PhotoStamps {
        generation: u64,
        stamps: Vec<crate::PhotoStamp>,
    },
    Error {
        message: String,
        fatal: bool,
    },
}

/// One worker, one pending command, one completed response, one cancellation flag.
/// No filesystem or catalog query runs in the host's UI thread.
pub struct Service {
    tx: Option<SyncSender<Command>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    busy: AtomicBool,
    handle: Option<JoinHandle<()>>,
}
impl Service {
    pub fn start(path: PathBuf, policy: MediaPolicy, limits: Limits) -> Result<Self> {
        Self::start_with_metadata(
            path,
            policy,
            limits,
            Arc::new(focusview_metadata::HeaderReader),
        )
    }
    pub fn start_with_metadata(
        path: PathBuf,
        policy: MediaPolicy,
        limits: Limits,
        metadata: Arc<dyn focusview_metadata::PhotoReader>,
    ) -> Result<Self> {
        let (tx, commands) = mpsc::sync_channel(1);
        let (events, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (c, s, p) = (cancel.clone(), stop.clone(), progress.clone());
        let handle = thread::Builder::new()
            .name("focusview-library".into())
            .spawn(move || {
                let (mut store, mut catalog) = match Store::open(path, limits) {
                    Ok(v) => v,
                    Err(message) => {
                        let _ = events.try_send(Event::Error {
                            message,
                            fatal: true,
                        });
                        return;
                    }
                };
                let mut query = Query::default();
                let mut duplicates = None;
                let first = query
                    .run(&catalog, &c)
                    .map(Event::Ready)
                    .unwrap_or_else(|message| Event::Error {
                        message,
                        fatal: false,
                    });
                if events.send(first).is_err() {
                    return;
                }
                while let Ok(command) = commands.recv() {
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    p.store(0, Ordering::Relaxed);
                    if let Command::PhotoPaths(limit) = command {
                        let selection = (|| {
                            if c.load(Ordering::Acquire) {
                                return Err("Cancelled photo selection.".to_owned());
                            }
                            if !(1..=2000).contains(&limit) {
                                return Err("Request 1–2000 saved photo paths.".to_owned());
                            }
                            let mut paths = Vec::new();
                            for entry in &catalog.entries {
                                if c.load(Ordering::Acquire) {
                                    return Err("Cancelled photo selection.".into());
                                }
                                if entry.kind.is_photo() {
                                    paths.push(entry.path.clone());
                                    if paths.len() == limit {
                                        break;
                                    }
                                }
                            }
                            Ok(Event::PhotoPaths {
                                generation: catalog.generation,
                                paths,
                            })
                        })()
                        .unwrap_or_else(|message| Event::Error {
                            message,
                            fatal: false,
                        });
                        if events.send(selection).is_err() {
                            break;
                        }
                        continue;
                    }
                    if let Command::PhotoStamps(filter) = command {
                        let selection = (|| {
                            if c.load(Ordering::Acquire) {
                                return Err("Cancelled saved-photo selection.".to_owned());
                            }
                            let stamps = if let Some(filter) = filter {
                                filter.photo_stamps(&catalog, &c, duplicates.as_ref())?
                            } else {
                                let mut stamps = Vec::new();
                                for entry in &catalog.entries {
                                    if c.load(Ordering::Acquire) {
                                        return Err("Cancelled saved-photo selection.".to_owned());
                                    }
                                    if entry.kind.is_photo() {
                                        stamps.push(crate::PhotoStamp::from(entry));
                                    }
                                }
                                stamps
                            };
                            Ok(Event::PhotoStamps {
                                generation: catalog.generation,
                                stamps,
                            })
                        })()
                        .unwrap_or_else(|message| Event::Error {
                            message,
                            fatal: false,
                        });
                        if events.send(selection).is_err() {
                            break;
                        }
                        continue;
                    }
                    let result = match command {
                        Command::FindDuplicates(mut q, options) => q
                            .validate()
                            .and_then(|()| crate::duplicates::find(&catalog, options, &c, &p))
                            .map(|index| {
                                duplicates = Some(index);
                                q.duplicates_only = true;
                                q.offset = 0;
                                query = q;
                                false
                            }),
                        Command::Query(q) => q.validate().and_then(|()| {
                            if q.duplicates_only && duplicates.is_none() {
                                return Err("Run an exact duplicate scan first.".into());
                            }
                            query = q;
                            Ok(false)
                        }),
                        command => (|| {
                            let watched = matches!(
                                &command,
                                Command::ReconcileRoot(_) | Command::ReconcilePaths { .. }
                            );
                            let source_change = matches!(
                                &command,
                                Command::RebuildRoot(_)
                                    | Command::ReconcileRoot(_)
                                    | Command::ReconcilePaths { .. }
                                    | Command::RemoveRoot(_)
                            );
                            let mut next = mutate(
                                &catalog,
                                command,
                                &policy,
                                limits,
                                &c,
                                &p,
                                metadata.as_ref(),
                            )?;
                            if watched && next == catalog {
                                return Ok(false);
                            }
                            next.generation = catalog
                                .generation
                                .checked_add(1)
                                .ok_or("Library generation exhausted")?;
                            store.commit(&next, &c)?;
                            catalog = next;
                            if !catalog.places_enabled {
                                query.places_only = false;
                            }
                            if source_change {
                                duplicates = None;
                                query.duplicates_only = false;
                                query.offset = 0;
                            }
                            Ok(true)
                        })(),
                    };
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    let event = match result {
                        Ok(published) => {
                            // A published write succeeds even if cancellation arrives just after rename.
                            if published {
                                c.store(false, Ordering::Release);
                            }
                            query
                                .run_with_duplicates(&catalog, &c, duplicates.as_ref())
                                .map(Event::Ready)
                                .unwrap_or_else(|message| Event::Error {
                                    message,
                                    fatal: false,
                                })
                        }
                        Err(message) => Event::Error {
                            message,
                            fatal: false,
                        },
                    };
                    if events.send(event).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx: Some(tx),
            rx,
            cancel,
            stop,
            progress,
            busy: AtomicBool::new(true),
            handle: Some(handle),
        })
    }
    pub fn submit(&self, command: Command) -> Result<()> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Library is deactivating.".into());
        }
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("Library is busy; wait for the current operation.".into());
        }
        self.cancel.store(false, Ordering::Release);
        let result = self
            .tx
            .as_ref()
            .ok_or("Library is deactivated")
            .and_then(|tx| {
                tx.try_send(command)
                    .map_err(|_| "Library worker is unavailable")
            });
        if result.is_err() {
            self.busy.store(false, Ordering::Release);
        }
        result.map_err(str::to_owned)
    }
    pub fn poll(&self) -> Option<Event> {
        let event = self.rx.try_recv().ok();
        if event.is_some() {
            self.busy.store(false, Ordering::Release);
        }
        event
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn inspected(&self) -> usize {
        self.progress.load(Ordering::Relaxed)
    }
    pub fn begin_shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.cancel();
        self.tx.take();
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn finish(&mut self) -> bool {
        if !self.is_finished() {
            return false;
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        true
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.begin_shutdown();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
fn entry<'a>(catalog: &'a mut Catalog, path: &std::path::Path) -> Result<&'a mut Entry> {
    catalog
        .entries
        .iter_mut()
        .find(|e| path_key(&e.path) == path_key(path))
        .ok_or("Item is no longer indexed.".into())
}
fn album(catalog: &mut Catalog, id: u64) -> Result<&mut Album> {
    catalog
        .albums
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or("Album is no longer available.".into())
}
fn mutate(
    catalog: &Catalog,
    command: Command,
    policy: &MediaPolicy,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
    metadata: &dyn focusview_metadata::PhotoReader,
) -> Result<Catalog> {
    if let Command::ReconcilePaths { root, paths } = command {
        return crate::scan::reconcile_paths(
            catalog, &root, paths, policy, limits, cancel, progress,
        );
    }
    if let Command::RebuildRoot(ref path) | Command::ReconcileRoot(ref path) = command {
        if matches!(&command, Command::ReconcileRoot(_))
            && !catalog.roots.iter().any(|r| path_key(r) == path_key(path))
        {
            return Err("Watched root was removed; stale hint ignored.".into());
        }
        return crate::scan::rebuild(catalog, path, policy, limits, cancel, progress);
    }
    if let Command::EnrichMetadata(paths) = command {
        return crate::enrichment::enrich(catalog, paths, limits, cancel, progress, metadata);
    }
    if let Command::EnrichPlaces(paths) = command {
        return crate::places::enrich(catalog, paths, limits, cancel, progress);
    }
    if matches!(&command, Command::EnrichAllPlaces) {
        return crate::places::enrich_all(catalog, limits, cancel, progress);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled; catalog unchanged.".into());
    }
    let mut next = catalog.clone();
    match command {
        Command::SetPlaces(enabled) => {
            next.places_enabled = enabled;
            if enabled {
                next.schema = next.schema.max(3);
            } else {
                next.places.clear();
            }
        }
        Command::RemoveRoot(path) => {
            let key = path_key(&path);
            next.roots.retain(|r| path_key(r) != key);
            next.entries.retain(|e| path_key(&e.root) != key);
            next.prune_albums();
        }
        Command::SetRating(path, rating) => entry(&mut next, &path)?.rating = rating.min(5),
        Command::SetSelectedRatings(paths, rating) => {
            if paths.is_empty() || paths.len() > limits.items {
                return Err("Choose a bounded nonempty library selection.".into());
            }
            for path in paths {
                if cancel.load(Ordering::Acquire) {
                    return Err("Selected ratings cancelled; catalog unchanged.".into());
                }
                entry(&mut next, &path)?.rating = rating.min(5);
            }
        }
        Command::SetTags(path, tags) => {
            let mut clean = Vec::new();
            for tag in tags {
                let tag = tag.trim();
                if tag.is_empty() {
                    continue;
                }
                if tag.len() > 64 || tag.chars().any(char::is_control) {
                    return Err(
                        "Each tag is limited to 64 bytes without control characters.".into(),
                    );
                }
                if !clean.iter().any(|t: &String| t.eq_ignore_ascii_case(tag)) {
                    clean.push(tag.to_owned());
                }
            }
            if clean.len() > 32 {
                return Err("At most 32 tags per item.".into());
            }
            entry(&mut next, &path)?.tags = clean;
        }
        Command::CreateAlbum(name) => {
            new_album(&mut next, name, Vec::new(), catalog.generation)?;
        }
        Command::CreateSelectedAlbum(name, paths) => {
            if paths.is_empty() || paths.len() > limits.items {
                return Err("Choose a bounded nonempty library selection.".into());
            }
            let mut selected = Vec::with_capacity(paths.len());
            let mut keys = std::collections::HashSet::new();
            for path in paths {
                if cancel.load(Ordering::Acquire) {
                    return Err("Selected album cancelled; catalog unchanged.".into());
                }
                let path = entry(&mut next, &path)?.path.clone();
                if keys.insert(path_key(&path)) {
                    selected.push(path);
                }
            }
            new_album(&mut next, name, selected, catalog.generation)?;
        }
        Command::AddToAlbum(id, path) => {
            let path = entry(&mut next, &path)?.path.clone();
            let album = album(&mut next, id)?;
            if !album.paths.iter().any(|p| path_key(p) == path_key(&path)) {
                album.paths.push(path);
            }
        }
        Command::RemoveFromAlbum(id, path) => album(&mut next, id)?
            .paths
            .retain(|p| path_key(p) != path_key(&path)),
        Command::RemoveAlbum(id) => next.albums.retain(|a| a.id != id),
        Command::Query(_)
        | Command::PhotoPaths(_)
        | Command::PhotoStamps(_)
        | Command::RebuildRoot(_)
        | Command::ReconcileRoot(_)
        | Command::ReconcilePaths { .. }
        | Command::EnrichMetadata(_)
        | Command::EnrichPlaces(_) => unreachable!(),
        Command::EnrichAllPlaces => unreachable!(),
        Command::FindDuplicates(..) => unreachable!(),
    }
    next.validate(limits)?;
    Ok(next)
}
fn new_album(
    catalog: &mut Catalog,
    name: String,
    paths: Vec<PathBuf>,
    generation: u64,
) -> Result<()> {
    let id = catalog
        .albums
        .iter()
        .map(|a| a.id)
        .max()
        .unwrap_or(0)
        .max(generation)
        .checked_add(1)
        .ok_or("Album identifiers exhausted")?;
    catalog.albums.push(Album {
        id,
        name: name.trim().into(),
        paths,
    });
    Ok(())
}
