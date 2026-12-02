use std::{path::Path, process::Command};

fn agf(importer: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agf"));
    command
        .env("AGF_ASSET_IMPORT_BIN", importer)
        .arg("assets")
        .args(args);
    command
}

#[test]
fn s01_acquisition_cli_delegates_to_local_stub_and_reports_a_missing_tool() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    #[cfg(windows)]
    let (name, script) = (
        "asset-import.bat",
        "@echo off\r\n:next\r\nif \"%~1\"==\"\" exit /b 17\r\necho %~1\r\nshift\r\ngoto next\r\n",
    );
    #[cfg(not(windows))]
    let (name, script) = (
        "asset-import",
        "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 17\n",
    );
    let stub = dir.path().join(name);
    std::fs::write(&stub, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))?;
    }

    let cases: &[(&[&str], &[&str])] = &[
        (
            &[
                "search",
                "stone wall",
                "--live",
                "--kind",
                "texture",
                "--project",
                "project data",
                "--json",
            ],
            &[
                "search",
                "stone wall",
                "--kind",
                "texture",
                "--project",
                "project data",
            ],
        ),
        (
            &["search", "--batch", "requests.json", "--json"],
            &["search", "--batch", "requests.json"],
        ),
        (
            &[
                "fetch",
                "source_a:stone",
                "--project",
                "project data",
                "--json",
            ],
            &["fetch", "source_a:stone", "--project", "project data"],
        ),
        (
            &["fetch", "--batch", "requests.json", "--json"],
            &["fetch", "--batch", "requests.json"],
        ),
        (
            &["pack-sets", "--dir", "pack data", "--json"],
            &["pack-sets", "--dir", "pack data"],
        ),
        (
            &["fetch", "--all", "--project", "project data"],
            &["fetch", "--all", "--project", "project data"],
        ),
    ];
    for (args, expected) in cases {
        let output = agf(&stub, args).output()?;
        assert_eq!(output.status.code(), Some(17), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8(output.stdout)?
                .lines()
                .collect::<Vec<_>>()
                .as_slice(),
            *expected
        );
    }

    let missing = dir.path().join("missing-asset-import.exe");
    let output = agf(&missing, &["search", "stone", "--kind", "texture"]).output()?;
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["errors"][0]["code"], "ASSETS_ERROR", "{report}");
    assert!(
        report["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("missing-asset-import.exe"),
        "{report}"
    );

    // The original installed-catalog search does not consult the external tool.
    let output = agf(&missing, &["search", "not-a-fixture"]).output()?;
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["query"], "not-a-fixture");
    Ok(())
}
