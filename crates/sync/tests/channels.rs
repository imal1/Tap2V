use anyhow::Result;
use std::{
    fs,
    net::{TcpListener, TcpStream},
    thread,
};
use tap2v_core::{Capture, Library, SyncTransport};
use tap2v_sync::*;
use tempfile::tempdir;

fn channel_pair() -> Result<(Channel, Channel)> {
    let alice = Identity::create()?;
    let bob = Identity::create()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let left = Peer {
        address,
        key: alice.public,
    };
    let right = Peer {
        address,
        key: bob.public,
    };
    let join = thread::spawn(move || Channel::accept(listener.accept().unwrap().0, &bob, &[left]));
    let a = Channel::connect(TcpStream::connect(address)?, &alice, &right)?;
    let b = join.join().unwrap()?;
    Ok((a, b))
}
#[test]
fn large_and_empty_frames() -> Result<()> {
    let (mut a, mut b) = channel_pair()?;
    let data = vec![0x82u8; 240_320];
    let sent = data.clone();
    let j = thread::spawn(move || -> Result<()> {
        a.send(&sent)?;
        a.send(&[])?;
        Ok(())
    });
    assert_eq!(b.receive()?, data);
    assert!(b.receive()?.is_empty());
    j.join().unwrap()
}
#[test]
fn unpaired_connection_is_rejected() -> Result<()> {
    let a = Identity::create()?;
    let b = Identity::create()?;
    let l = TcpListener::bind("127.0.0.1:0")?;
    let address = l.local_addr()?;
    let peer = Peer {
        address,
        key: b.public,
    };
    let t = thread::spawn(move || Channel::accept(l.accept().unwrap().0, &b, &[]).is_err());
    assert!(Channel::connect(TcpStream::connect(address)?, &a, &peer).is_err());
    assert!(t.join().unwrap());
    Ok(())
}
#[test]
fn durable_ack_and_reconnect_deletion() -> Result<()> {
    let x = tempdir()?;
    let y = tempdir()?;
    let mut first = Library::open(x.path())?;
    let mut second = Library::open(y.path())?;
    let id = first.capture(Capture::text("测试"), 1)?.unwrap();
    let second_id = second.capture(Capture::text("other"), 2)?.unwrap();
    for pass in 0..2 {
        let (mut a, mut b) = channel_pair()?;
        let t = thread::spawn(move || -> Result<Library> {
            for _ in 0..5 {
                exchange(&mut b, &mut second, false)?;
            }
            Ok(second)
        });
        for _ in 0..5 {
            exchange(&mut a, &mut first, true)?;
        }
        second = t.join().unwrap()?;
        assert_eq!(first.clip(&second_id)?.label(), "other");
        let reopened = Library::open(y.path())?;
        if pass == 0 {
            assert_eq!(reopened.clip(&id)?.label(), "测试");
            first.remove(std::slice::from_ref(&id))?;
        } else {
            assert!(reopened.clip(&id).is_err());
        }
    }
    Ok(())
}
#[test]
fn cloud_ciphertext_roundtrip_and_wrong_key() -> Result<()> {
    let cloud = tempdir()?;
    let a = tempdir()?;
    let b = tempdir()?;
    let mut first = Library::open(a.path())?;
    let mut second = Library::open(b.path())?;
    let text = "not-visible-in-the-container";
    let id = first.capture(Capture::text(text), 1)?.unwrap();
    let key = cloud_key(&first)?;
    assert_eq!(parse_cloud_key(&format_key(&key))?, key);
    let mut client = Cloud::new(cloud.path().into(), &key)?;
    client.sync(&mut first)?;
    let blob = fs::read(cloud.path().join(first.device()).join(format!("{id}.tv")))?;
    assert!(!blob.windows(text.len()).any(|s| s == text.as_bytes()));
    let mut wrong = Cloud::new(cloud.path().into(), &[42; 32])?;
    assert!(wrong.sync(&mut second).is_err());
    assert!(second.index.all().is_empty());
    let mut other = Cloud::new(cloud.path().into(), &key)?;
    other.sync(&mut second)?;
    assert_eq!(second.clip(&id)?.label(), text);
    Ok(())
}

#[test]
fn cloud_replacements_with_the_same_timestamp_propagate_edits_and_deletions() -> Result<()> {
    let cloud = tempdir()?;
    let a = tempdir()?;
    let b = tempdir()?;
    let mut first = Library::open(a.path())?;
    let mut second = Library::open(b.path())?;
    let key = cloud_key(&first)?;
    let mut sender = Cloud::new(cloud.path().into(), &key)?;
    let mut receiver = Cloud::new(cloud.path().into(), &key)?;
    let id = first.capture(Capture::text("before"), 1)?.unwrap();
    let file = cloud.path().join(first.device()).join(format!("{id}.tv"));
    let publish = |sender: &mut Cloud, db: &mut Library| -> Result<u64> {
        assert_eq!(sender.sync(db)?, 1);
        let output = fs::File::options().write(true).open(&file)?;
        // Simulate a provider that preserves mtimes across atomic replacements.
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        output.set_modified(time)?;
        drop(output);
        let info = fs::metadata(&file)?;
        assert_eq!(info.modified()?, time);
        Ok(info.len())
    };
    let len = publish(&mut sender, &mut first)?;
    assert_eq!(receiver.sync(&mut second)?, 1);
    assert_eq!(second.clip(&id)?.label(), "before");
    first.edit(&id, None, Some(Capture::text("edited")), None)?;
    assert_eq!(publish(&mut sender, &mut first)?, len);
    assert_eq!(receiver.sync(&mut second)?, 1);
    assert_eq!(second.clip(&id)?.label(), "edited");
    assert_eq!(receiver.sync(&mut second)?, 0);
    first.remove(std::slice::from_ref(&id))?;
    publish(&mut sender, &mut first)?;
    assert_eq!(receiver.sync(&mut second)?, 1);
    assert!(second.clip(&id).is_err());
    assert_eq!(receiver.sync(&mut second)?, 0);
    Ok(())
}

#[test]
fn pairing_codes_require_private_network_and_different_key() -> Result<()> {
    let key = Identity::create()?;
    let token = key.code(PORT);
    let suffix = token.split('#').nth(1).unwrap();
    assert!(Peer::parse(&format!("tap2v1@8.8.8.8:1000#{suffix}")).is_err());
    let mut conf = Settings::default();
    assert!(
        conf.pair(
            &key,
            Peer::parse(&format!("tap2v1@127.0.0.1:1000#{suffix}"))?
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn restricted_backlog_not_sent_over_either_transport() -> Result<()> {
    use tap2v_core::{Clause, Exclusion, Field, Match, Privacy};
    let home = tempdir()?;
    let other = tempdir()?;
    let remote = tempdir()?;
    let mut ui = Library::open(home.path())?;
    let private = ui.capture(Capture::text("newly excluded"), 1)?.unwrap();
    let titled = ui.capture(Capture::text("untagged"), 2)?.unwrap();
    ui.edit(&titled, Some("classified".to_owned()), None, None)?;
    let shared = ui.capture(Capture::text("visible"), 3)?.unwrap();
    let mut sender = Library::replica(home.path())?;
    let mut receiver = Library::replica(other.path())?;
    let mut privacy = Privacy::default();
    for (field, pattern) in [(Field::Text, "excluded"), (Field::Title, "classified")] {
        privacy.exclusions.push(Exclusion {
            enabled: true,
            name: pattern.to_owned(),
            rule: Clause::new(field, Match::Contains, pattern),
        });
    }
    ui.set_privacy(&privacy)?;
    let (mut a, mut b) = channel_pair()?;
    let worker = thread::spawn(move || -> Result<Library> {
        for _ in 0..4 {
            exchange(&mut b, &mut receiver, false)?;
        }
        Ok(receiver)
    });
    for _ in 0..4 {
        exchange(&mut a, &mut sender, true)?;
    }
    let receiver = worker.join().unwrap()?;
    assert_eq!(receiver.clip(&shared)?.label(), "visible");
    let mut cloud = Cloud::new(remote.path().into(), &cloud_key(&ui)?)?;
    cloud.sync(&mut sender)?;
    for id in [private, titled] {
        assert!(receiver.read(&id).is_err());
        assert!(
            !remote
                .path()
                .join(ui.device())
                .join(format!("{id}.tv"))
                .exists()
        );
        assert!(ui.clip(&id).is_ok());
    }
    assert!(
        remote
            .path()
            .join(ui.device())
            .join(format!("{shared}.tv"))
            .is_file()
    );
    assert!(sender.index.all().is_empty());
    Ok(())
}

#[test]
fn recovery_key_mismatch_cannot_publish_or_advance_cursor() -> Result<()> {
    let cloud = tempdir()?;
    let a = tempdir()?;
    let b = tempdir()?;
    let mut first = Library::open(a.path())?;
    let mut second = Library::open(b.path())?;
    let key = cloud_key(&first)?;
    let mut client = Cloud::new(cloud.path().into(), &key)?;
    client.sync(&mut first)?;
    let id = second.capture(Capture::text("local only"), 1)?.unwrap();
    let mut wrong = Cloud::new(cloud.path().into(), &[42; 32])?;
    assert!(wrong.sync(&mut second).is_err());
    assert!(!cloud.path().join(second.device()).exists());
    assert_eq!(second.cursor("icloud")?, 0);
    let mut correct = Cloud::new(cloud.path().into(), &key)?;
    correct.sync(&mut second)?;
    client.sync(&mut first)?;
    assert_eq!(first.clip(&id)?.label(), "local only");
    first.remove(std::slice::from_ref(&id))?;
    client.sync(&mut first)?;
    correct.sync(&mut second)?;
    assert!(second.clip(&id).is_err());
    Ok(())
}

#[test]
fn remote_record_not_echoed_or_skipped_by_another_peer() -> Result<()> {
    let a = tempdir()?;
    let b = tempdir()?;
    let mut ui = Library::open(a.path())?;
    let mut remote = Library::open(b.path())?;
    let id = remote.capture(Capture::text("incoming"), 10)?.unwrap();
    ui.merge_from(Some("first"), &[remote.read(&id)?])?;
    assert!(ui.next_for_sync("first")?.is_none());
    assert_eq!(ui.next_for_sync("other")?.unwrap().1.id, id);
    let local_id = ui.capture(Capture::text("do not skip"), 11)?.unwrap();
    remote.remove(std::slice::from_ref(&id))?;
    ui.merge_from(Some("first"), &[remote.read(&id)?])?;
    assert_eq!(ui.next_for_sync("first")?.unwrap().1.id, local_id);
    assert!(ui.clip(&id).is_err());
    Ok(())
}

#[test]
fn simultaneous_first_launch_keeps_one_recovery_key_and_identity() -> Result<()> {
    let temp = tempdir()?;
    let db = Library::open(temp.path())?;
    let wait = std::sync::Arc::new(std::sync::Barrier::new(6));
    let workers: Vec<_> = (0..6)
        .map(|_| {
            let dir = temp.path().to_path_buf();
            let start = wait.clone();
            thread::spawn(move || -> Result<_> {
                let connection = Library::replica(&dir);
                start.wait();
                let connection = connection?;
                Ok((cloud_key(&connection)?, Identity::load(&connection)?.public))
            })
        })
        .collect();
    for worker in workers {
        let result = worker.join().unwrap()?;
        assert_eq!(result, (cloud_key(&db)?, Identity::load(&db)?.public));
    }
    Ok(())
}

#[test]
fn deleted_cloud_store_waits_for_explicit_republish_across_launches() -> Result<()> {
    let home = tempdir()?;
    let cloud = tempdir()?;
    let mut db = Library::open(home.path())?;
    let key = cloud_key(&db)?;
    db.capture(Capture::text("before deletion"), 1)?;
    let mut client = Cloud::new(cloud.path().into(), &key)?;
    assert_eq!(client.sync(&mut db)?, 1);
    fs::remove_dir_all(cloud.path().join(db.device()))?;
    fs::remove_file(cloud.path().join("key-check"))?;
    drop(db);
    let mut db = Library::open(home.path())?;
    let mut client = Cloud::new(cloud.path().into(), &key)?;
    db.capture(Capture::text("after deletion"), 2)?;
    assert!(client.sync(&mut db).unwrap_err().is::<MissingCloudMarker>());
    assert_eq!(db.cursor("icloud")?, 1);
    assert_eq!(fs::read_dir(cloud.path())?.count(), 0);
    reset_cloud(&db)?;
    assert_eq!(client.sync(&mut db)?, 2);
    assert_eq!(fs::read_dir(cloud.path().join(db.device()))?.count(), 2);
    Ok(())
}

#[cfg(feature = "qa")]
#[test]
fn both_services_can_send_large_attachments_at_the_same_time() -> Result<()> {
    let (x, y) = (tempdir()?, tempdir()?);
    let (mut left, mut right) = (Library::replica(x.path())?, Library::replica(y.path())?);
    let a = Capture::image(vec![31; 2 * 1024 * 1024]);
    let b = Capture::image(vec![92; 2 * 1024 * 1024]);
    let id_a = left.capture(a.clone(), 1)?.unwrap();
    let id_b = right.capture(b.clone(), 2)?.unwrap();
    let (alice, bob) = channel_pair()?;
    let key_a = format!("lan:{}", base64_key(&alice.peer));
    let key_b = format!("lan:{}", base64_key(&bob.peer));
    let first = Service::connected(x.path().into(), Identity::create()?, alice, |_, _| {});
    let second = Service::connected(y.path().into(), Identity::create()?, bob, |_, _| {});
    for worker in [&first, &second] {
        assert_eq!(worker.wait()?, Status::Connected);
        assert_eq!(worker.wait()?, Status::Changed(1));
        assert_eq!(worker.wait()?, Status::Changed(1));
    }
    assert!(left.cursor(&key_a)? >= 1 && right.cursor(&key_b)? >= 1);
    assert_eq!(left.clip(&id_b)?, b);
    assert_eq!(right.clip(&id_a)?, a);
    Ok(())
}

#[cfg(feature = "qa")]
fn base64_key(key: &[u8; 32]) -> String {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(key)
}
