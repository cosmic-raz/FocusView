//! No owner-default/UserChoice edits, process launch or startup registration.
//! The shell remains responsible for the user's default-app choice.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};
#[cfg(windows)]
pub mod windows;
pub const APPLICATION: &str = "FocusView Rust";
pub const CAPABILITIES: &str = r"Software\FocusViewRust\Capabilities";
pub const PROG_ID: &str = "FocusViewRust.Media.1";
pub const PROG_KEY: &str = r"Software\Classes\FocusViewRust.Media.1";
pub const APP_KEY: &str = r"Software\Classes\Applications\focusview-rust.exe";
pub const REGISTERED: &str = r"Software\RegisteredApplications";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidPath,
    InvalidExtension,
    Limit,
    Conflict,
    Changed,
    Io,
    PartialRollback,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Other(u32, Vec<u8>),
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address {
    pub key: String,
    pub name: String,
}
impl Address {
    pub fn new(key: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
        }
    }
}
pub type Snapshot = BTreeMap<Address, Value>;
pub trait Store {
    /// Reads only the three Rust-owned trees and this app's RegisteredApplications
    /// value. No Classes extension defaults or UserChoice tree is needed.
    fn snapshot(&self) -> Result<Snapshot>;
    fn get(&self, address: &Address) -> Result<Option<Value>>;
    fn set(&mut self, address: &Address, value: Option<&Value>) -> Result<()>;
    fn remove_empty_keys(&mut self) -> Result<()>;
    fn notify(&self);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotRegistered,
    RegisteredHere,
    RegisteredElsewhere,
}
#[derive(Clone, Debug)]
pub struct Plan {
    executable: PathBuf,
    extensions: Vec<String>,
}
impl Plan {
    pub fn new(executable: &Path, extensions: impl IntoIterator<Item = String>) -> Result<Self> {
        let text = executable.to_str().ok_or(Error::InvalidPath)?;
        if !executable.is_absolute()
            || text.len() > 32767
            || text.chars().any(|c| c.is_control() || c == '"')
            || !executable
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        {
            return Err(Error::InvalidPath);
        }
        let mut path = PathBuf::new();
        for c in executable.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !path.pop() {
                        return Err(Error::InvalidPath);
                    }
                }
                _ => path.push(c.as_os_str()),
            }
        }
        if !path.is_absolute() {
            return Err(Error::InvalidPath);
        }
        let mut normalized = BTreeSet::new();
        let mut count = 0;
        for extension in extensions {
            count += 1;
            if count > 512 {
                return Err(Error::Limit);
            }
            normalized.insert(normalize_extension(&extension)?);
        }
        if normalized.is_empty() {
            return Err(Error::InvalidExtension);
        }
        Ok(Self {
            executable: path,
            extensions: normalized.into_iter().collect(),
        })
    }
    pub fn executable(&self) -> &Path {
        &self.executable
    }
    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }
    pub fn command(&self) -> String {
        format!("\"{}\" \"%1\"", self.executable.display())
    }
    pub fn icon(&self) -> String {
        format!("\"{}\",0", self.executable.display())
    }
    pub fn values(&self) -> Snapshot {
        let mut values = Snapshot::new();
        let mut add = |key: &str, name: &str, value: String| {
            values.insert(Address::new(key, name), Value::Text(value));
        };
        add(CAPABILITIES, "ApplicationName", APPLICATION.into());
        add(
            CAPABILITIES,
            "ApplicationDescription",
            "A fast, minimalist photo and video viewer for Windows.".into(),
        );
        add(CAPABILITIES, "ApplicationIcon", self.icon());
        add(
            CAPABILITIES,
            "ApplicationPath",
            self.executable.to_string_lossy().into_owned(),
        );
        add(PROG_KEY, "", "FocusView Rust supported media".into());
        add(APP_KEY, "FriendlyAppName", APPLICATION.into());
        for key in [PROG_KEY, APP_KEY] {
            add(&format!(r"{key}\DefaultIcon"), "", self.icon());
            add(&format!(r"{key}\shell\open\command"), "", self.command());
        }
        for extension in &self.extensions {
            add(
                &format!(r"{CAPABILITIES}\FileAssociations"),
                extension,
                PROG_ID.into(),
            );
            add(
                &format!(r"{APP_KEY}\SupportedTypes"),
                extension,
                String::new(),
            );
        }
        add(REGISTERED, APPLICATION, CAPABILITIES.into());
        values
    }
    pub fn classify(&self, current: &Snapshot) -> Status {
        let reg = Address::new(REGISTERED, APPLICATION);
        let cap = Address::new(CAPABILITIES, "ApplicationPath");
        let command = self.command();
        let exe = self.executable.to_string_lossy();
        let has_registration = current.contains_key(&reg);
        let matches = |a: &Address, expected: &str| matches!(current.get(a),Some(Value::Text(v))if v.eq_ignore_ascii_case(expected));
        let here = matches(&reg, CAPABILITIES)
            && matches(&cap, &exe)
            && [PROG_KEY, APP_KEY].iter().all(|key| {
                matches(
                    &Address::new(format!(r"{key}\shell\open\command"), ""),
                    &command,
                )
            });
        if here {
            Status::RegisteredHere
        } else if has_registration || current.values().next().is_some() {
            Status::RegisteredElsewhere
        } else {
            Status::NotRegistered
        }
    }
    fn ownership(&self, current: &Snapshot) -> Result<()> {
        let desired = self.values();
        for address in [
            Address::new(REGISTERED, APPLICATION),
            Address::new(CAPABILITIES, "ApplicationPath"),
            Address::new(format!(r"{APP_KEY}\shell\open\command"), ""),
            Address::new(format!(r"{PROG_KEY}\shell\open\command"), ""),
        ] {
            if let Some(existing) = current.get(&address)
                && !matches!((existing,desired.get(&address)),(Value::Text(a),Some(Value::Text(b))) if a.eq_ignore_ascii_case(b))
            {
                return Err(Error::Conflict);
            }
        }
        // Partial trees with no ownership markers cannot be silently adopted.
        for root in [CAPABILITIES, PROG_KEY, APP_KEY] {
            let present = current
                .keys()
                .any(|a| a.key == root || a.key.starts_with(&format!("{root}\\")));
            let marker = if root == CAPABILITIES {
                Address::new(root, "ApplicationPath")
            } else {
                Address::new(format!(r"{root}\shell\open\command"), "")
            };
            if present && !current.contains_key(&marker) {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
    pub fn register(&self, store: &mut dyn Store) -> Result<()> {
        let before = store.snapshot()?;
        if before.len() > 4096 {
            return Err(Error::Limit);
        }
        self.ownership(&before)?;
        self.publish_registration(store, &before)
    }
    pub fn previous_copy(&self, current: &Snapshot) -> Option<Self> {
        let Value::Text(path) = current.get(&Address::new(CAPABILITIES, "ApplicationPath"))? else {
            return None;
        };
        let previous = Self::new(Path::new(path), self.extensions.clone()).ok()?;
        (previous.classify(current) == Status::RegisteredHere
            && previous.ownership(current).is_ok())
        .then_some(previous)
    }
    /// Explicit replacement after the host presents both executable paths.
    /// The expected prior registration is rechecked before any write.
    pub fn replace_registered(&self, previous: &Self, store: &mut dyn Store) -> Result<()> {
        let before = store.snapshot()?;
        if before.len() > 4096 {
            return Err(Error::Limit);
        }
        if previous.classify(&before) != Status::RegisteredHere {
            return Err(Error::Changed);
        }
        previous.ownership(&before)?;
        self.publish_registration(store, &before)
    }
    fn publish_registration(&self, store: &mut dyn Store, before: &Snapshot) -> Result<()> {
        let desired = self.values();
        let mut updates = Vec::new();
        for (address, value) in before {
            if extension_slot(address)
                && owned_extension_value(address, value)
                && !desired.contains_key(address)
            {
                updates.push((address.clone(), None));
            }
        }
        // Publish RegisteredApplications last, after every referenced value.
        for (address, value) in &desired {
            if address.key != REGISTERED {
                updates.push((address.clone(), Some(value.clone())));
            }
        }
        updates.push((
            Address::new(REGISTERED, APPLICATION),
            Some(Value::Text(CAPABILITIES.into())),
        ));
        transact(store, before, updates)?;
        store.notify();
        Ok(())
    }
    pub fn unregister(&self, store: &mut dyn Store) -> Result<bool> {
        let before = store.snapshot()?;
        if self.classify(&before) != Status::RegisteredHere {
            return Ok(false);
        }
        self.ownership(&before)?;
        let desired = self.values();
        let mut updates = vec![];
        for (address, value) in &before {
            if desired
                .get(address)
                .is_some_and(|expected| same_value(expected, value))
                || (extension_slot(address) && owned_extension_value(address, value))
            {
                updates.push((address.clone(), None));
            }
        }
        updates.sort_by_key(|(a, _)| if a.key == REGISTERED { 0 } else { 1 });
        transact(store, &before, updates)?;
        store.remove_empty_keys()?;
        store.notify();
        Ok(true)
    }
}
fn transact(
    store: &mut dyn Store,
    before: &Snapshot,
    updates: Vec<(Address, Option<Value>)>,
) -> Result<()> {
    let mut applied: Vec<(Address, Option<Value>, Option<Value>)> = vec![];
    for (address, value) in updates {
        let previous = before.get(&address).cloned();
        let result = (|| {
            if store.get(&address)? != previous {
                return Err(Error::Changed);
            }
            store.set(&address, value.as_ref())
        })();
        if let Err(error) = result {
            let mut rollback_failed = false;
            for (address, old, new) in applied.into_iter().rev() {
                match store.get(&address) {
                    Ok(current) if current == new => {
                        if store.set(&address, old.as_ref()).is_err() {
                            rollback_failed = true;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => rollback_failed = true,
                }
            }
            return Err(if rollback_failed {
                Error::PartialRollback
            } else {
                error
            });
        }
        applied.push((address, previous, value));
    }
    Ok(())
}
pub fn normalize_extension(value: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    if !(2..=16).contains(&value.len())
        || !value.starts_with('.')
        || !value.bytes().skip(1).all(|b| b.is_ascii_alphanumeric())
    {
        Err(Error::InvalidExtension)
    } else {
        Ok(value)
    }
}
fn extension_slot(address: &Address) -> bool {
    (address.key == format!(r"{CAPABILITIES}\FileAssociations")
        || address.key == format!(r"{APP_KEY}\SupportedTypes"))
        && normalize_extension(&address.name).is_ok()
}
fn owned_extension_value(address: &Address, value: &Value) -> bool {
    matches!(value,Value::Text(v)if if address.key.ends_with("SupportedTypes"){v.is_empty()}else{v.eq_ignore_ascii_case(PROG_ID)})
}
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}
