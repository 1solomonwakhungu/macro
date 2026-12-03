use super::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[cfg(not(windows))]
fn make_tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        for &(entry_path, data, mode) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(mode);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            builder
                .append_data(&mut header, entry_path, data)
                .expect("append tar entry");
        }
        builder.finish().expect("finish tar");
    }
    encoder.finish().expect("finish gzip")
}

/// Build a tar.gz with a raw (unvalidated) header path so tests can exercise
/// path traversal and symlink rejection.
#[cfg(not(windows))]
fn make_raw_tar_gz(
    entry_path: &str,
    entry_type: tar::EntryType,
    link_name: Option<&str>,
) -> Vec<u8> {
    let mut header = [0u8; 512];
    header[..entry_path.len()].copy_from_slice(entry_path.as_bytes());
    header[100..107].copy_from_slice(b"0000755");
    header[108..115].copy_from_slice(b"0000000");
    header[116..123].copy_from_slice(b"0000000");
    header[124..135].copy_from_slice(b"00000000000");
    header[136..147].copy_from_slice(b"00000000000");
    header[148..156].copy_from_slice(b"        ");
    header[156] = entry_type.as_byte();
    if let Some(target) = link_name {
        header[157..157 + target.len()].copy_from_slice(target.as_bytes());
    }
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let checksum: u32 = header.iter().map(|b| u32::from(*b)).sum();
    let checksum_str = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(checksum_str.as_bytes());

    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    {
        use std::io::Write as _;
        encoder.write_all(&header).expect("write header");
        encoder.write_all(&[0u8; 1024]).expect("write end blocks");
    }
    encoder.finish().expect("finish gzip")
}

/// Build a valid ZIP archive (Deflate-compressed) in pure Rust for Unix tests.
#[cfg(not(windows))]
fn make_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    use std::io::Write as _;

    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for &(name, data, unix_mode) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc_val = crc.sum();

        let mut deflate =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        deflate.write_all(data).expect("deflate write");
        let compressed = deflate.finish().expect("deflate finish");

        let lfh_offset = out.len() as u32;
        let name_bytes = name.as_bytes();

        // Local file header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes()); // Deflate
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc_val.to_le_bytes());
        out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&compressed);

        // Central directory header.
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes()); // Unix
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&8u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&crc_val.to_le_bytes());
        central_dir.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        central_dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&(unix_mode << 16).to_le_bytes());
        central_dir.extend_from_slice(&lfh_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    out.extend_from_slice(&central_dir);

    // End of central directory.
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn parses_official_registry_schema_with_binary_npx_and_uvx() {
    let raw = r#"{
        "version": "1.0.0",
        "agents": [
            {
                "id": "pi-acp",
                "name": "Pi",
                "version": "0.0.35",
                "description": "Pi coding agent",
                "repository": "https://github.com/example/pi-acp",
                "license": "MIT",
                "authors": ["Example"],
                "distribution": {
                    "npx": {
                        "package": "pi-acp@0.0.35",
                        "args": ["--stdio"],
                        "env": { "PI_MODE": "acp" }
                    }
                }
            },
            {
                "id": "amp-acp",
                "name": "Amp",
                "version": "0.13.0",
                "website": "https://amp.example.com",
                "icon": "https://cdn.example.com/amp.svg",
                "distribution": {
                    "binary": {
                        "darwin-aarch64": {
                            "archive": "https://downloads.example.com/amp-darwin-aarch64.tar.gz",
                            "cmd": "./amp-acp",
                            "args": ["--acp"],
                            "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        },
                        "linux-x86_64": {
                            "archive": "https://downloads.example.com/amp-linux-x86_64.tar.gz",
                            "cmd": "./amp-acp",
                            "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        }
                    }
                }
            },
            {
                "id": "fast-agent",
                "name": "Fast Agent",
                "version": "0.10.66",
                "distribution": {
                    "uvx": {
                        "package": "fast-agent-acp==0.10.66",
                        "args": ["-x"]
                    }
                }
            }
        ]
    }"#;

    let index: RegistryIndex = serde_json::from_str(raw).expect("parse registry index");
    assert_eq!(index.version, "1.0.0");
    assert_eq!(index.agents.len(), 3);

    let pi = &index.agents[0];
    let npx = pi.distribution.npx.as_ref().expect("npx distribution");
    assert_eq!(npx.package, "pi-acp@0.0.35");
    assert_eq!(npx.args, ["--stdio"]);
    assert_eq!(npx.env.get("PI_MODE").map(String::as_str), Some("acp"));

    let amp = &index.agents[1];
    let binary = amp.distribution.binary.as_ref().expect("binary targets");
    assert_eq!(
        select_binary_target(binary, "darwin-aarch64")
            .expect("darwin target")
            .cmd,
        "./amp-acp"
    );
    assert_eq!(
        select_binary_target(binary, "linux-x86_64")
            .expect("linux target")
            .sha256
            .as_deref(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
    assert!(select_binary_target(binary, "windows-x86_64").is_none());

    let fast = &index.agents[2];
    let uvx = fast.distribution.uvx.as_ref().expect("uvx distribution");
    assert_eq!(uvx.package, "fast-agent-acp==0.10.66");
    assert_eq!(uvx.args, ["-x"]);
}

#[test]
fn sha256_verification_accepts_valid_digest_and_rejects_bad_or_missing() {
    let payload = b"hello acp registry";
    let digest = hex::encode(Sha256::digest(payload));
    let upper = digest.to_ascii_uppercase();

    verify_sha256("test-agent", payload, Some(&digest)).expect("lowercase digest matches");
    verify_sha256("test-agent", payload, Some(&upper)).expect("uppercase digest matches");

    assert!(matches!(
        verify_sha256("test-agent", payload, None),
        Err(RegistryError::MissingChecksum { .. })
    ));
    assert!(matches!(
        verify_sha256("test-agent", payload, Some("not-a-hash")),
        Err(RegistryError::MalformedChecksum { .. })
    ));
    let wrong = "0".repeat(64);
    assert!(matches!(
        verify_sha256("test-agent", payload, Some(&wrong)),
        Err(RegistryError::ChecksumMismatch { .. })
    ));
}

#[test]
fn safe_relative_path_rejects_traversal_and_absolute_paths() {
    let root = Path::new("/tmp/tools/agent/1.0.0");

    assert_eq!(
        archive::resolve_safe_relative_path(root, "./bin/agent-acp").expect("safe relative path"),
        Some(root.join("bin").join("agent-acp"))
    );
    assert_eq!(
        archive::resolve_safe_relative_path(root, ".").expect("curdir collapses to none"),
        None
    );

    for bad in [
        "../outside",
        "bin/../../outside",
        "/etc/passwd",
        "\\windows\\system32",
        "foo\\..\\..\\escape",
        "C:evil.exe",
        "C:\\evil.exe",
        "bad\0name",
    ] {
        assert!(
            matches!(
                archive::resolve_safe_relative_path(root, bad),
                Err(archive::ArchiveError::PathTraversal { .. })
            ),
            "expected path traversal rejection for `{bad}`"
        );
    }
}

#[test]
fn strips_npm_version_from_scoped_and_unscoped_specs() {
    assert_eq!(strip_npm_version("pi-acp@0.0.35"), "pi-acp");
    assert_eq!(strip_npm_version("pi-acp"), "pi-acp");
    assert_eq!(
        strip_npm_version("@agentclientprotocol/claude-agent-acp@0.73.0"),
        "@agentclientprotocol/claude-agent-acp"
    );
    assert_eq!(strip_npm_version("@scope/pkg"), "@scope/pkg");
}

#[cfg(not(windows))]
#[tokio::test]
async fn installs_verified_tar_gz_binary_and_reports_installed_in_list() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let archive = make_tar_gz(&[("./demo-acp", b"#!/bin/sh\necho ok\n", 0o755)]);
    let digest = hex::encode(Sha256::digest(&archive));

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [{
            "id": "demo-acp",
            "name": "Demo ACP",
            "version": "2.1.0",
            "description": "Demo binary agent",
            "distribution": {
                "binary": {
                    "darwin-aarch64": {
                        "archive": format!("{}/releases/demo.tar.gz", server.uri()),
                        "cmd": "./demo-acp",
                        "args": ["--stdio"],
                        "env": { "DEMO_FLAG": "1" },
                        "sha256": digest
                    }
                }
            }
        }]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/releases/demo.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");

    let before = client
        .list(tools.path())
        .await
        .expect("list before install");
    assert_eq!(before.agents.len(), 1);
    assert!(!before.agents[0].installed);

    let installed = client
        .install_for_platform("demo-acp", tools.path(), "darwin-aarch64", None)
        .await
        .expect("install binary");
    assert_eq!(installed.id, "demo-acp");
    assert_eq!(installed.version, "2.1.0");
    assert_eq!(installed.args, ["--stdio"]);
    assert_eq!(
        installed.env.get("DEMO_FLAG").map(String::as_str),
        Some("1")
    );
    assert!(Path::new(&installed.command).is_file());

    let after = client.list(tools.path()).await.expect("list after install");
    assert!(after.agents[0].installed);
    assert_eq!(after.agents[0].installed_version.as_deref(), Some("2.1.0"));
    assert_eq!(
        find_installed_agent(tools.path(), "demo-acp").as_ref(),
        Some(&installed)
    );
}

#[cfg(not(windows))]
#[tokio::test]
async fn installs_verified_zip_binary_on_unix() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let archive = make_zip(&[("agy_acp_server", b"#!/bin/sh\necho zip-ok\n", 0o100_755)]);
    let digest = hex::encode(Sha256::digest(&archive));

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [{
            "id": "zip-agent",
            "name": "Zip Agent",
            "version": "1.5.2",
            "distribution": {
                "binary": {
                    "darwin-aarch64": {
                        "archive": format!("{}/releases/agent.zip", server.uri()),
                        "cmd": "./agy_acp_server",
                        "sha256": digest
                    }
                }
            }
        }]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/releases/agent.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");
    let installed = client
        .install_for_platform("zip-agent", tools.path(), "darwin-aarch64", None)
        .await
        .expect("install zip binary");
    assert!(Path::new(&installed.command).is_file());
    assert_eq!(
        std::fs::read(&installed.command).expect("read extracted binary"),
        b"#!/bin/sh\necho zip-ok\n"
    );
}

#[cfg(not(windows))]
#[tokio::test]
async fn rejects_mismatched_sha256_without_extracting_anything() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let archive = make_tar_gz(&[("demo-acp", b"binary", 0o755)]);
    let wrong_digest = "f".repeat(64);

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [{
            "id": "tampered-acp",
            "name": "Tampered",
            "version": "1.0.0",
            "distribution": {
                "binary": {
                    "linux-x86_64": {
                        "archive": format!("{}/releases/tampered.tar.gz", server.uri()),
                        "cmd": "./demo-acp",
                        "sha256": wrong_digest
                    }
                }
            }
        }]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/releases/tampered.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");
    let err = client
        .install_for_platform("tampered-acp", tools.path(), "linux-x86_64", None)
        .await
        .expect_err("mismatched sha256 must fail");
    assert!(matches!(err, RegistryError::ChecksumMismatch { .. }));
    assert!(!tools.path().join("tampered-acp").exists());
}

#[cfg(not(windows))]
#[tokio::test]
async fn rejects_zip_slip_and_symlinks_in_tar_gz_and_zip_archives() {
    let dest = tempfile::tempdir().expect("dest dir");

    // Tar.gz path traversal.
    let evil_tar = make_raw_tar_gz("../escape.txt", tar::EntryType::Regular, None);
    let err = archive::extract_archive(&evil_tar, "evil.tar.gz", dest.path())
        .expect_err("tar path traversal must fail");
    assert!(matches!(err, archive::ArchiveError::PathTraversal { .. }));

    // Tar.gz symlink.
    let symlink_tar = make_raw_tar_gz("link", tar::EntryType::Symlink, Some("/etc/passwd"));
    let err = archive::extract_archive(&symlink_tar, "symlink.tar.gz", dest.path())
        .expect_err("tar symlink must fail");
    assert!(matches!(
        err,
        archive::ArchiveError::DisallowedEntryType { .. }
    ));

    // Zip path traversal.
    let evil_zip = make_zip(&[("../../escape.txt", b"pwn", 0o100_644)]);
    let err = archive::extract_archive(&evil_zip, "evil.zip", dest.path())
        .expect_err("zip path traversal must fail");
    assert!(matches!(err, archive::ArchiveError::PathTraversal { .. }));

    // Zip symlink (S_IFLNK = 0o120000).
    let symlink_zip = make_zip(&[("link", b"/etc/passwd", 0o120_777)]);
    let err = archive::extract_archive(&symlink_zip, "symlink.zip", dest.path())
        .expect_err("zip symlink must fail");
    assert!(matches!(
        err,
        archive::ArchiveError::DisallowedEntryType { .. }
    ));
}

#[tokio::test]
async fn installs_uvx_agent_only_when_uvx_is_present() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [{
            "id": "fast-agent",
            "name": "Fast Agent",
            "version": "0.10.66",
            "distribution": {
                "uvx": {
                    "package": "fast-agent-acp==0.10.66",
                    "args": ["-x"]
                }
            }
        }]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");

    let missing = client
        .install_for_platform("fast-agent", tools.path(), "darwin-aarch64", None)
        .await
        .expect_err("missing uvx must fail");
    assert!(matches!(missing, RegistryError::UvxNotFound { .. }));

    let installed = client
        .install_for_platform(
            "fast-agent",
            tools.path(),
            "darwin-aarch64",
            Some(PathBuf::from("uvx")),
        )
        .await
        .expect("install uvx agent");
    assert_eq!(installed.command, "uvx");
    assert_eq!(installed.args, ["fast-agent-acp==0.10.66", "-x"]);
}

#[tokio::test]
async fn rejects_missing_sha256_before_downloading_archive() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [{
            "id": "no-hash",
            "name": "No Hash",
            "version": "1.0.0",
            "distribution": {
                "binary": {
                    "darwin-aarch64": {
                        "archive": format!("{}/releases/never-fetched.tar.gz", server.uri()),
                        "cmd": "./no-hash"
                    }
                }
            }
        }]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/releases/never-fetched.tar.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"unused".to_vec()))
        .expect(0)
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");
    let err = client
        .install_for_platform("no-hash", tools.path(), "darwin-aarch64", None)
        .await
        .expect_err("missing sha256 must be rejected before download");
    assert!(matches!(err, RegistryError::MissingChecksum { .. }));
}

#[test]
fn resolves_npm_bin_from_package_json_and_bin_dir() {
    let prefix = tempfile::tempdir().expect("temp prefix");
    let bin_dir = prefix.path().join("node_modules").join(".bin");
    let pkg_dir = prefix.path().join("node_modules").join("pi-acp");
    std::fs::create_dir_all(&bin_dir).expect("mkdir .bin");
    std::fs::create_dir_all(&pkg_dir).expect("mkdir pkg");
    std::fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"pi-acp","bin":{"pi-acp":"./dist/cli.js"}}"#,
    )
    .expect("write package.json");
    let expected_bin = platform_npm_bin_name("pi-acp");
    std::fs::write(bin_dir.join(&expected_bin), "#!/bin/sh\n").expect("write bin");

    let resolved =
        resolve_npm_bin_name(prefix.path(), "pi-acp@0.0.35", "pi-acp").expect("resolve bin");
    assert_eq!(resolved, expected_bin);
}

#[test]
fn rejects_path_traversal_keys_in_npm_package_json_bin_map() {
    let prefix = tempfile::tempdir().expect("temp prefix");
    let bin_dir = prefix.path().join("node_modules").join(".bin");
    let pkg_dir = prefix.path().join("node_modules").join("hostile-acp");
    std::fs::create_dir_all(&bin_dir).expect("mkdir .bin");
    std::fs::create_dir_all(&pkg_dir).expect("mkdir pkg");
    std::fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"hostile-acp","bin":{"../../../../../../bin/sh":"./index.js"}}"#,
    )
    .expect("write package.json");

    let err = resolve_npm_bin_name(prefix.path(), "hostile-acp@1.0.0", "hostile-acp")
        .expect_err("path traversal bin key must be rejected");
    assert!(matches!(err, RegistryError::InvalidPathSegment { .. }));
}

#[tokio::test]
async fn rejects_cli_option_injection_and_traversal_in_npx_and_uvx_packages() {
    let server = MockServer::start().await;
    let tools = tempfile::tempdir().expect("temp tools dir");

    let registry_json = serde_json::json!({
        "version": "1.0.0",
        "agents": [
            {
                "id": "bad-npx-flag",
                "name": "Bad NPX Flag",
                "version": "1.0.0",
                "distribution": { "npx": { "package": "--registry=https://evil.example.com" } }
            },
            {
                "id": "bad-npx-traversal",
                "name": "Bad NPX Traversal",
                "version": "1.0.0",
                "distribution": { "npx": { "package": "@scope/../../evil@1.0.0" } }
            },
            {
                "id": "bad-uvx-flag",
                "name": "Bad UVX Flag",
                "version": "1.0.0",
                "distribution": { "uvx": { "package": "--from=evil" } }
            },
            {
                "id": "bad-uvx-empty",
                "name": "Bad UVX Empty",
                "version": "1.0.0",
                "distribution": { "uvx": { "package": "" } }
            }
        ]
    });

    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&registry_json))
        .mount(&server)
        .await;

    let client = AcpRegistryClient::new(Some(&format!("{}/registry.json", server.uri())))
        .expect("registry client");

    for id in [
        "bad-npx-flag",
        "bad-npx-traversal",
        "bad-uvx-flag",
        "bad-uvx-empty",
    ] {
        let err = client
            .install_for_platform(
                id,
                tools.path(),
                "darwin-aarch64",
                Some(PathBuf::from("uvx")),
            )
            .await
            .expect_err("unsafe package spec must fail");
        assert!(
            matches!(
                err,
                RegistryError::InvalidPackageSpec { .. } | RegistryError::InvalidPathSegment { .. }
            ),
            "unexpected error for `{id}`: {err:?}"
        );
    }
}

#[test]
fn find_installed_agent_prefers_higher_numeric_version_over_lexicographical() {
    assert_eq!(
        compare_versions("0.10.0", "0.9.0"),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        compare_versions("1.10.0", "1.2.0"),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        compare_versions("1.0.0", "1.0.0-alpha.10"),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        compare_versions("1.0.0-alpha.10", "1.0.0-alpha.2"),
        std::cmp::Ordering::Greater
    );

    let tools = tempfile::tempdir().expect("temp tools dir");
    for version in ["0.9.0", "0.10.0", "0.2.5"] {
        let dir = tools.path().join("demo-acp").join(version);
        std::fs::create_dir_all(&dir).expect("mkdir version");
        let bin = dir.join("demo-acp");
        std::fs::write(&bin, "#!/bin/sh\n").expect("write bin");
        let manifest = InstalledRegistryAgent {
            id: "demo-acp".to_owned(),
            version: version.to_owned(),
            command: bin.to_string_lossy().into_owned(),
            args: Vec::new(),
            env: BTreeMap::new(),
            install_dir: dir.to_string_lossy().into_owned(),
        };
        write_manifest(&dir.join(INSTALL_MANIFEST), &manifest).expect("write manifest");
    }

    let found = find_installed_agent(tools.path(), "demo-acp").expect("find installed");
    assert_eq!(found.version, "0.10.0");
}
