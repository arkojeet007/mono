// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical registry probe. Every logical key is remapped beneath a
//! fresh Software\Koru\IntegrationProbes subtree. Never broadcasts or launches.

#[cfg(windows)]
pub use koru_url_scheme::directory_integration;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/platform/directory.rs"]
mod native;

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use directory_integration::{Installation, Location, Plan, RawValue, Registry, Snapshot};
    use std::time::{SystemTime, UNIX_EPOCH};
    if std::env::args().skip(1).collect::<Vec<_>>() != ["--isolated-fixture"] {
        return Err(std::io::Error::other(
            "pass --isolated-fixture to create a fresh retained registry fixture",
        ));
    }
    struct Isolated {
        prefix: String,
        native: native::NativeRegistry,
    }
    impl Isolated {
        fn map(&self, at: &Location) -> Location {
            assert!(!at.key.split('\\').any(|part| part == ".."));
            Location {
                key: format!("{}\\{}", self.prefix, at.key),
                name: at.name.clone(),
            }
        }
    }
    impl Registry for Isolated {
        fn read(&self, at: &Location) -> std::io::Result<Option<RawValue>> {
            self.native.read(&self.map(at))
        }
        fn write(&mut self, at: &Location, value: Option<&RawValue>) -> std::io::Result<()> {
            self.native.write(&self.map(at), value)
        }
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut registry = Isolated {
        prefix: format!(
            r"Software\Koru\IntegrationProbes\{}-{stamp}",
            std::process::id()
        ),
        native: native::NativeRegistry,
    };
    let path = Location {
        key: "Environment".into(),
        name: "Path".into(),
    };
    assert_eq!(registry.read(&path)?, None, "never reuse a fixture");
    let mut units: Vec<u16> = r"%USERPROFILE%\bin;;C:\other;".encode_utf16().collect();
    units.push(0xd800); // Deliberately non-Unicode: raw UTF-16 must round-trip.
    units.push(0);
    let original = RawValue {
        kind: 2,
        bytes: units.into_iter().flat_map(u16::to_le_bytes).collect(),
    };
    registry.write(&path, Some(&original))?;
    let sentinel = Location {
        key: "Other".into(),
        name: "Untouched".into(),
    };
    let bytes = RawValue {
        kind: 3,
        bytes: vec![0, 255, 19],
    };
    registry.write(&sentinel, Some(&bytes))?;
    let association = Location {
        key: r"Software\Classes\.txt".into(),
        name: String::new(),
    };
    let association_value = RawValue {
        kind: 1,
        bytes: wide("OtherEditor.Text")
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
    };
    registry.write(&association, Some(&association_value))?;
    let stable = Installation::new(
        r"C:\fixture Koru 日\stable\koru.exe"
            .encode_utf16()
            .collect(),
        "stable",
    )?;
    let beta = Installation::new(
        r"C:\fixture Koru 日\beta\koru.exe".encode_utf16().collect(),
        "beta",
    )?;
    let apply =
        |registry: &mut Isolated, installation: &Installation, enabled| -> std::io::Result<()> {
            let snapshot = Snapshot::capture(registry, installation)?;
            Plan::prepare(&snapshot, installation, enabled, true)?.apply(registry)
        };
    apply(&mut registry, &stable, true)?;
    assert!(
        Snapshot::capture(&registry, &stable)?
            .state(&stable)?
            .enabled()
    );
    let after = registry.read(&path)?;
    assert_eq!(
        Snapshot::capture(&registry, &stable)?.state(&stable)?.file,
        directory_integration::Handler::ThisBuild
    );
    let file_command = Location {
        key: r"Software\Classes\*\shell\Koru.OpenFile\command".into(),
        name: String::new(),
    };
    let expected = RawValue {
        kind: 1,
        bytes: wide("\"C:\\fixture Koru 日\\stable\\koru.exe\" -- \"%1\"")
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
    };
    assert_eq!(registry.read(&file_command)?, Some(expected));
    apply(&mut registry, &stable, true)?;
    assert_eq!(registry.read(&path)?, after, "repeat enable is idempotent");
    apply(&mut registry, &beta, true)?;
    Plan::prepare_cleanup(&Snapshot::capture(&registry, &stable)?, &stable, true)?
        .apply(&mut registry)?;
    assert!(Snapshot::capture(&registry, &beta)?.state(&beta)?.enabled());
    Plan::prepare_cleanup(&Snapshot::capture(&registry, &beta)?, &beta, true)?
        .apply(&mut registry)?;
    for channel in ["stable", "beta"] {
        assert_eq!(
            registry.read(&Location {
                key: directory_integration::PREFERENCES.into(),
                name: channel.into()
            })?,
            Some(RawValue {
                kind: 4,
                bytes: 1u32.to_le_bytes().to_vec()
            }),
            "uninstall preserves the explicit preference"
        );
    }
    assert_eq!(registry.read(&path)?, Some(original.clone()));
    assert_eq!(registry.read(&sentinel)?, Some(bytes));
    assert_eq!(registry.read(&association)?, Some(association_value));
    assert!(registry.read(&file_command)?.is_none());
    let bad = RawValue {
        kind: 3,
        bytes: vec![1, 2, 3],
    };
    registry.write(&path, Some(&bad))?;
    let snapshot = Snapshot::capture(&registry, &stable)?;
    assert!(Plan::prepare(&snapshot, &stable, true, true).is_err());
    assert_eq!(registry.read(&path)?, Some(bad));
    registry.write(&path, Some(&original))?;
    println!(
        "PASS raw REG_EXPAND_SZ/non-Unicode bytes, idempotence, two-channel ownership, cleanup, malformed-value refusal, unrelated sentinel"
    );
    println!("Retained fixture: HKCU\\{}", registry.prefix);
    println!("No real PATH, Explorer keys, broadcasts or processes were used.");
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This opt-in registry probe requires Windows.");
    std::process::exit(2);
}
