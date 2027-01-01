use focusview_associations::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::Path,
};
#[derive(Default)]
struct Memory {
    map: RefCell<Snapshot>,
    writes: usize,
    fail: BTreeSet<usize>,
    race: RefCell<Option<(Address, Value)>>,
    notifications: Cell<usize>,
}
impl Store for Memory {
    fn snapshot(&self) -> Result<Snapshot> {
        Ok(self.map.borrow().clone())
    }
    fn get(&self, address: &Address) -> Result<Option<Value>> {
        if let Some((target, value)) = self.race.borrow_mut().take() {
            self.map.borrow_mut().insert(target, value);
        }
        Ok(self.map.borrow().get(address).cloned())
    }
    fn set(&mut self, address: &Address, value: Option<&Value>) -> Result<()> {
        self.writes += 1;
        if self.fail.remove(&self.writes) {
            return Err(Error::Io);
        }
        if let Some(value) = value {
            self.map.borrow_mut().insert(address.clone(), value.clone());
        } else {
            self.map.borrow_mut().remove(address);
        }
        Ok(())
    }
    fn remove_empty_keys(&mut self) -> Result<()> {
        Ok(())
    }
    fn notify(&self) {
        self.notifications.set(self.notifications.get() + 1);
    }
}
fn plan() -> Plan {
    #[cfg(windows)]
    let path = Path::new(r"C:\Synthetic Folder\FocusView\FocusView.exe");
    #[cfg(not(windows))]
    let path = Path::new("/synthetic folder/FocusView.exe");
    Plan::new(path, [".PNG".into(), " .jpg ".into(), ".png".into()]).unwrap()
}
#[test]
fn independent_quoted_plan_never_writes_extension_defaults_or_userchoice() {
    let plan = plan();
    assert_eq!(plan.extensions(), [".jpg", ".png"]);
    assert_eq!(
        plan.command(),
        format!("\"{}\" \"%1\"", plan.executable().display())
    );
    for address in plan.values().keys() {
        assert!(!address.key.contains("UserChoice"));
        assert!(!address.key.starts_with(r"Software\Classes\."));
        assert!(!address.key.contains(r"Software\FocusViewRust\"));
        assert!(
            address.key.contains(r"Software\FocusView\")
                || address.key == PROG_KEY
                || address.key.starts_with(&format!("{PROG_KEY}\\"))
                || address.key == REGISTERED
                || address.key == APP_KEY
                || address.key.starts_with(&format!("{APP_KEY}\\"))
        );
    }
    for extension in [
        "",
        ".",
        "jpg",
        ".a-b",
        ".png\\open",
        ".png\0",
        ".abcdefghijklmnop",
    ] {
        assert!(normalize_extension(extension).is_err());
    }
    assert!(Plan::new(Path::new("relative.exe"), [".png".into()]).is_err());
    #[cfg(windows)]
    assert!(Plan::new(Path::new("C:\\bad\"path\\viewer.exe"), [".png".into()]).is_err());
}
#[test]
fn register_refresh_and_unregister_preserve_foreign_values() {
    let plan = plan();
    let mut store = Memory::default();
    assert_eq!(
        plan.classify(&store.snapshot().unwrap()),
        Status::NotRegistered
    );
    plan.register(&mut store).unwrap();
    assert_eq!(
        plan.classify(&store.snapshot().unwrap()),
        Status::RegisteredHere
    );
    let foreign = Address::new(APP_KEY, "ForeignCustomization");
    store
        .map
        .borrow_mut()
        .insert(foreign.clone(), Value::Other(3, vec![1, 2, 3]));
    let stale = Address::new(format!(r"{CAPABILITIES}\FileAssociations"), ".old");
    store
        .map
        .borrow_mut()
        .insert(stale.clone(), Value::Text(PROG_ID.into()));
    plan.register(&mut store).unwrap();
    assert!(!store.map.borrow().contains_key(&stale));
    assert!(plan.unregister(&mut store).unwrap());
    assert_eq!(store.map.borrow().len(), 1);
    assert!(store.map.borrow().contains_key(&foreign));
    assert!(!plan.unregister(&mut store).unwrap());
    assert_eq!(store.notifications.get(), 3);
}
#[test]
fn another_install_or_unowned_partial_tree_is_never_overwritten_or_removed() {
    for address in [
        Address::new(CAPABILITIES, "ApplicationPath"),
        Address::new(format!(r"{APP_KEY}\shell\open\command"), ""),
        Address::new(PROG_KEY, "unknown"),
    ] {
        let plan = plan();
        let mut store = Memory::default();
        store
            .map
            .borrow_mut()
            .insert(address, Value::Text("foreign install".into()));
        let before = store.snapshot().unwrap();
        assert_eq!(plan.register(&mut store), Err(Error::Conflict));
        assert!(!plan.unregister(&mut store).unwrap());
        assert_eq!(store.snapshot().unwrap(), before);
        assert_eq!(store.writes, 0);
    }
}
#[test]
fn every_failed_write_rolls_back_without_publishing_partial_registration() {
    let plan = plan();
    let count = plan.values().len();
    for failure in 1..=count {
        let mut store = Memory {
            fail: [failure].into(),
            ..Default::default()
        };
        assert_eq!(plan.register(&mut store), Err(Error::Io));
        assert!(store.snapshot().unwrap().is_empty(), "write {failure}");
        assert_eq!(store.notifications.get(), 0);
    }
}
#[test]
fn rollback_failure_is_reported_without_false_success() {
    let plan = plan();
    let mut store = Memory {
        fail: [3, 4].into(),
        ..Default::default()
    };
    assert_eq!(plan.register(&mut store), Err(Error::PartialRollback));
    assert!(
        !store
            .map
            .borrow()
            .contains_key(&Address::new(REGISTERED, APPLICATION))
    );
    assert_eq!(store.notifications.get(), 0);
}
#[test]
fn concurrent_foreign_change_is_preserved_and_aborts_publication() {
    let plan = plan();
    let address = plan
        .values()
        .keys()
        .find(|a| a.key != REGISTERED)
        .unwrap()
        .clone();
    let foreign = Value::Text("new foreign value".into());
    let mut store = Memory {
        race: RefCell::new(Some((address.clone(), foreign.clone()))),
        ..Default::default()
    };
    assert_eq!(plan.register(&mut store), Err(Error::Changed));
    assert_eq!(store.map.borrow().get(&address), Some(&foreign));
    assert_eq!(store.writes, 0);
}
#[test]
fn explicit_portable_copy_replacement_rechecks_old_ownership_and_old_uninstall_refuses() {
    let previous = plan();
    let mut store = Memory::default();
    previous.register(&mut store).unwrap();
    let moved = Plan::new(
        &previous
            .executable()
            .parent()
            .unwrap()
            .join("moved")
            .join("FocusView.exe"),
        [".png".into()],
    )
    .unwrap();
    assert_eq!(moved.register(&mut store), Err(Error::Conflict));
    let captured = moved.previous_copy(&store.snapshot().unwrap()).unwrap();
    assert_eq!(captured.executable(), previous.executable());
    moved.replace_registered(&captured, &mut store).unwrap();
    assert_eq!(
        moved.classify(&store.snapshot().unwrap()),
        Status::RegisteredHere
    );
    assert!(!previous.unregister(&mut store).unwrap());
    assert!(moved.unregister(&mut store).unwrap());
    assert!(store.snapshot().unwrap().is_empty());
}
#[test]
fn same_ascii_path_case_is_owned_for_unregistration() {
    let plan = plan();
    let mut store = Memory::default();
    plan.register(&mut store).unwrap();
    for value in store.map.borrow_mut().values_mut() {
        if let Value::Text(text) = value {
            *text = text.to_ascii_uppercase();
        }
    }
    assert_eq!(
        plan.classify(&store.snapshot().unwrap()),
        Status::RegisteredHere
    );
    assert!(plan.unregister(&mut store).unwrap());
    assert!(store.snapshot().unwrap().is_empty());
}
#[cfg(windows)]
#[test]
fn real_windows_adapter_uses_only_a_disposable_volatile_root() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut store =
        windows::Registry::isolated(&format!("m7-{}-{nonce}", std::process::id())).unwrap();
    let plan = plan();
    assert!(store.snapshot().unwrap().is_empty());
    plan.register(&mut store).unwrap();
    assert_eq!(
        plan.classify(&store.snapshot().unwrap()),
        Status::RegisteredHere
    );
    assert_eq!(
        store
            .get(&Address::new(format!(r"{APP_KEY}\shell\open\command"), ""))
            .unwrap(),
        Some(Value::Text(plan.command()))
    );
    assert_eq!(
        store.set(
            &Address::new(r"Software\Classes\.png", ""),
            Some(&Value::Text("must-not-write".into()))
        ),
        Err(Error::InvalidPath)
    );
    assert!(plan.unregister(&mut store).unwrap());
    assert!(store.snapshot().unwrap().is_empty());
}
