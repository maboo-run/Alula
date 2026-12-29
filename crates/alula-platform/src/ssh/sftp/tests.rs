use super::*;
use std::io::Cursor;

fn version() -> Vec<u8> {
    vec![0, 0, 0, 5, 2, 0, 0, 0, 3]
}

fn reply(bytes: &mut Vec<u8>, code: u8, id: u32, payload: &[u8]) {
    bytes.extend_from_slice(&(5 + payload.len() as u32).to_be_bytes());
    bytes.push(code);
    bytes.extend_from_slice(&id.to_be_bytes());
    bytes.extend_from_slice(payload);
}

fn sent(mut packets: &[u8]) -> Vec<u8> {
    let mut codes = Vec::new();
    while !packets.is_empty() {
        let len = u32::from_be_bytes(packets[..4].try_into().unwrap()) as usize;
        codes.push(packets[4]);
        packets = &packets[len + 4..];
    }
    codes
}

fn fields(items: &[u32]) -> Vec<u8> {
    items.iter().flat_map(|v| v.to_be_bytes()).collect()
}

#[test]
fn non_utf8_names_skip_their_longname_and_attributes_and_reset_each_list() {
    let mut bytes = version();
    for i in [0, 4] {
        reply(&mut bytes, HANDLE, i + 1, &[0, 0, 0, 1, b'h']);
        let names = if i == 0 {
            vec![b"before".as_slice(), &[0xff], b"after"]
        } else {
            vec![b"valid".as_slice()]
        };
        let mut body = fields(&[names.len() as u32]);
        for name in names {
            body.extend_from_slice(&fields(&[name.len() as u32]));
            body.extend_from_slice(name);
            body.extend_from_slice(&[0, 0, 0, 2, b'x', 0xfe]);
            body.extend_from_slice(&fields(&[15, 0, 8, 123, 456, 0o100644, 100, 200]));
        }
        reply(&mut bytes, NAME, i + 2, &body);
        reply(&mut bytes, STATUS, i + 3, &fields(&[EOF]));
        reply(&mut bytes, STATUS, i + 4, &fields(&[0]));
    }
    let mut client = Client::new(Cursor::new(bytes), Vec::new()).unwrap();
    let found = client.list(".").unwrap();
    assert_eq!(client.skipped_entries(), 1);
    assert_eq!(
        found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["after", "before"]
    );
    assert!(
        found
            .iter()
            .all(|e| e.modified == Some(200) && e.size == Some(8))
    );
    assert_eq!(client.list(".").unwrap()[0].name, "valid");
    assert_eq!(client.skipped_entries(), 0);
}

#[test]
fn listing_orders_all_packets_by_directory_lowercase_and_exact_name() {
    let mut bytes = version();
    reply(&mut bytes, HANDLE, 1, &[0, 0, 0, 1, b'h']);
    for (id, names) in [
        (
            2,
            [
                ("beta", 0o100644),
                ("Zoo", 0o040755),
                ("étude", 0o100644),
                ("écho", 0o100644),
            ],
        ),
        (
            3,
            [
                ("ÉTUDE", 0o100644),
                ("alpha", 0o040755),
                ("Bravo", 0o120777),
                ("BETA", 0o100644),
            ],
        ),
    ] {
        let mut body = fields(&[names.len() as u32]);
        for (name, mode) in names {
            body.extend_from_slice(&fields(&[name.len() as u32]));
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(&fields(&[0, PERMISSIONS, mode]));
        }
        reply(&mut bytes, NAME, id, &body);
    }
    reply(&mut bytes, STATUS, 4, &fields(&[EOF]));
    reply(&mut bytes, STATUS, 5, &fields(&[0]));
    let mut client = Client::new(Cursor::new(bytes), Vec::new()).unwrap();
    let found = client.list(".").unwrap();
    assert_eq!(
        found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        [
            "alpha", "Zoo", "BETA", "beta", "Bravo", "écho", "ÉTUDE", "étude"
        ]
    );
}

#[test]
fn mismatched_staging_ownership_or_exposed_mode_aborts_before_content_is_sent() {
    for (uid, gid, mode) in [(9, 2, 0o600), (1, 9, 0o600), (1, 2, 0o644)] {
        let mut bytes = version();
        reply(&mut bytes, ATTRS, 1, &fields(&[6, 1, 2, 0o100644]));
        reply(&mut bytes, HANDLE, 2, &[0, 0, 0, 1, b'h']);
        reply(
            &mut bytes,
            ATTRS,
            3,
            &fields(&[6, uid, gid, 0o100000 | mode]),
        );
        reply(&mut bytes, STATUS, 4, &fields(&[0]));
        reply(&mut bytes, STATUS, 5, &fields(&[0]));
        let mut client = Client::new(Cursor::new(bytes), Vec::new()).unwrap();
        client.posix_rename = true;
        let err = client.save("file", b"old", b"confidential").unwrap_err();
        assert_eq!(err.to_string(), permissions_error());
        assert!(client.connected());
        assert_eq!(sent(&client.writer), [1, LSTAT, OPEN, FSTAT, CLOSE, REMOVE]);
    }
}

#[test]
fn server_acknowledgement_alone_cannot_publish_wrong_mode_or_short_file() {
    let original = fields(&[7, 0, 0, 1, 2, 0o100750]);
    for (size, mode) in [(3, 0o600), (1, 0o750)] {
        let mut bytes = version();
        reply(&mut bytes, ATTRS, 1, &original);
        reply(&mut bytes, HANDLE, 2, &[0, 0, 0, 1, b't']);
        reply(&mut bytes, ATTRS, 3, &fields(&[7, 0, 0, 1, 2, 0o100600]));
        reply(&mut bytes, STATUS, 4, &fields(&[0]));
        reply(&mut bytes, ATTRS, 5, &original);
        reply(&mut bytes, HANDLE, 6, &[0, 0, 0, 1, b'o']);
        reply(&mut bytes, STATUS, 7, &fields(&[EOF]));
        for id in 8..=10 {
            reply(&mut bytes, STATUS, id, &fields(&[0]));
        }
        reply(
            &mut bytes,
            ATTRS,
            11,
            &fields(&[7, 0, size, 1, 2, 0o100000 | mode]),
        );
        reply(&mut bytes, STATUS, 12, &fields(&[0]));
        let mut client = Client::new(Cursor::new(bytes), Vec::new()).unwrap();
        client.posix_rename = true;
        assert!(client.save("file", b"", b"new").is_err());
        assert!(client.connected());
        assert_eq!(
            sent(&client.writer),
            [
                1, LSTAT, OPEN, FSTAT, WRITE, LSTAT, OPEN, READ, CLOSE, FSETSTAT, CLOSE, LSTAT,
                REMOVE
            ]
        );
    }
}

#[test]
fn invalid_frames_do_not_allocate_unbounded_memory_or_reuse_the_stream() {
    for tail in [
        vec![255; 4],
        vec![0, 0, 0, 4],
        vec![0, 0, 0, 5, NAME],
        vec![0, 0, 0, 5, NAME, 0, 0, 0, 99],
    ] {
        let mut client = Client::new(Cursor::new([version(), tail].concat()), Vec::new()).unwrap();
        assert!(client.home().is_err());
        assert!(!client.connected());
        let size = client.writer.len();
        assert!(client.home().is_err());
        assert_eq!(size, client.writer.len());
    }
}

#[test]
fn unsupported_atomic_rename_and_invalid_paths_fail_without_writing() {
    let mut client = Client::new(Cursor::new(version()), Vec::new()).unwrap();
    let initial = client.writer.len();
    assert!(client.save("file", b"base", b"edit").is_err());
    assert!(client.create("bad\0path", b"contents").is_err());
    assert!(client.mkdir("").is_err());
    assert_eq!(client.writer.len(), initial);
}

#[cfg(unix)]
mod local_server {
    use super::*;
    use std::{
        fs, io,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
        path::Path,
        process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    };

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Use the local SFTP subsystem directly over pipes, never a network
    /// connection, user host configuration or credentials.
    fn with_server(test: impl FnOnce(&mut Client<ChildStdout, ChildStdin>, &Path)) {
        let Some(server) = [
            "/usr/libexec/sftp-server",
            "/usr/lib/openssh/sftp-server",
            "/usr/libexec/openssh/sftp-server",
            "/usr/lib/ssh/sftp-server",
        ]
        .into_iter()
        .find(|s| Path::new(s).is_file()) else {
            eprintln!("Local OpenSSH sftp-server unavailable");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut process = Server(
            Command::new(server)
                .current_dir(&root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut sftp = Client::new(
            process.0.stdout.take().unwrap(),
            process.0.stdin.take().unwrap(),
        )
        .unwrap();
        assert_eq!(Path::new(&sftp.home().unwrap()), root);
        test(&mut sftp, &root);
    }

    #[test]
    fn list_create_transfer_and_rename_never_clobber() {
        with_server(|client, root| {
            let file = "清单 ' $() [data].txt";
            let folder = "目录 with spaces";
            let data = (0..CHUNK * 3 + 21).map(|x| x as u8).collect::<Vec<_>>();
            client.mkdir(folder).unwrap();
            client.create("empty", b"").unwrap();
            client.upload(file, &mut data.as_slice()).unwrap();
            assert_eq!(fs::read(root.join(file)).unwrap(), data);
            let entries = client.list(root.to_str().unwrap()).unwrap();
            assert_eq!(entries.len(), 3);
            assert_eq!(entries[0].name, folder);
            assert_eq!(entries[0].kind, Kind::Directory);
            let item = entries.iter().find(|e| e.name == file).unwrap();
            assert_eq!(item.kind, Kind::File);
            assert_eq!(item.size, Some(data.len() as u64));
            assert!(item.modified.is_some());
            assert!(client.read(file, data.len() - 1).is_err());
            assert_eq!(client.read(file, data.len()).unwrap(), data);
            assert_eq!(client.read("empty", 0).unwrap(), b"");
            assert!(client.upload(file, &mut &b"other"[..]).is_err());
            assert!(client.rename("empty", file).is_err());
            assert!(client.create("empty", b"oops").is_err());
            assert!(client.mkdir(folder).is_err());
            let target = format!("{folder}/new-name");
            client.rename(file, &target).unwrap();
            assert!(!root.join(file).exists());
            let mut out = Vec::new();
            client.download(&target, &mut out).unwrap();
            assert_eq!(out, data);
            assert!(client.rmdir(folder).is_err());
            client.remove_file(&target).unwrap();
            client.rmdir(folder).unwrap();
            client.remove_file("empty").unwrap();
            assert!(client.list(".").unwrap().is_empty());
        });
    }

    #[test]
    fn same_size_conflicts_and_links_leave_the_original_intact() {
        with_server(|client, root| {
            let file = root.join("script");
            fs::write(&file, b"base").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
            symlink("script", root.join("link")).unwrap();
            symlink("missing", root.join("dangling")).unwrap();
            assert!(client.save("link", b"base", b"edit").is_err());
            assert!(client.create("dangling", b"oops").is_err());
            assert!(root.join("link").is_symlink());
            assert_eq!(client.read("link", 4).unwrap(), b"base");
            fs::write(&file, b"live").unwrap();
            assert!(client.save("script", b"base", b"edit").is_err());
            assert_eq!(fs::read(&file).unwrap(), b"live");
            assert_eq!(client.list(".").unwrap().len(), 3);
            let before = fs::metadata(&file).unwrap();
            client.save("script", b"live", b"new text").unwrap();
            let after = fs::metadata(&file).unwrap();
            assert_eq!(
                (before.uid(), before.gid(), before.mode()),
                (after.uid(), after.gid(), after.mode())
            );
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o751
            );
            assert_eq!(client.read("script", 100).unwrap(), b"new text");
            client.save("script", b"new text", b"").unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
            assert!(client.save("script", b"", b"override").is_err());
            assert_eq!(fs::read(&file).unwrap(), b"");
            assert_eq!(client.list(".").unwrap().len(), 3);
        });
    }

    #[test]
    fn partial_uploads_are_cleaned_up_and_new_targets_are_not_overwritten() {
        struct FailedReader;
        impl Read for FailedReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("truncated local source"))
            }
        }

        with_server(|client, root| {
            let mut partial = b"partial".as_slice().chain(FailedReader);
            assert!(client.upload("partial", &mut partial).is_err());
            assert!(client.list(".").unwrap().is_empty());
            struct ConcurrentCreation<'a>(&'a Path);
            impl Read for ConcurrentCreation<'_> {
                fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                    fs::write(self.0.join("raced"), b"external")?;
                    Ok(0)
                }
            }
            assert!(
                client
                    .upload("raced", &mut ConcurrentCreation(root))
                    .is_err()
            );
            assert_eq!(fs::read(root.join("raced")).unwrap(), b"external");
            assert_eq!(client.list(".").unwrap().len(), 1);
        });
    }
}
