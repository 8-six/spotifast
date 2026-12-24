use super::{
    CachedPlaylist, PlaylistCacheRows, playlist_data_path, read_cached_playlist,
    read_incremental_playlist_cache_file, read_playlist_cache, read_playlist_manifest,
    write_cached_playlist, write_incremental_playlist_cache_file,
};
use crate::api::models::{PlayableItem, PlaylistItem, Track};

#[test]
fn the_original_complete_cache_format_remains_readable() {
    let cached: CachedPlaylist = serde_json::from_str(r#"{"snapshot":"old","items":[]}"#).unwrap();

    assert_eq!(cached.snapshot, "old");
    assert_eq!(cached.total, None);
    assert_eq!(cached.next_offset, None);
}

#[tokio::test]
async fn cached_local_track_labels_are_normalized_on_restore() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-local-labels-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let raw: PlaylistItem = serde_json::from_value(serde_json::json!({
        "added_at": "2026-10-26T10:00:00Z", "is_local": true,
        "item": {
            "type": "track",
            "uri": "spotify:local:Tan+Bi%C3%B3nica:Boquitas+Pintadas:Tel%C3%A9fonos:180",
            "name": "Tel%C3%A9fonos", "duration_ms": 180_000, "is_local": true,
            "artists": [{"name": "Tan+Bi%C3%B3nica"}],
            "album": {"name": "Boquitas+Pintadas"}
        }
    }))
    .unwrap();
    let mut expected = raw.clone();
    let Some(PlayableItem::Track(track)) = expected.item.as_mut() else {
        panic!("a local file is a track");
    };
    track.name = "Teléfonos".into();
    track.artists[0].name = "Tan Biónica".into();
    track.album.as_mut().unwrap().name = "Boquitas Pintadas".into();
    // Cache rows can store either the session's `item` or the Web API's `track`.
    let mut api_row = raw.clone();
    api_row.track = api_row.item.take();
    let mut expected_api = expected.clone();
    expected_api.track = expected_api.item.take();
    for incremental in [false, true] {
        let path = root.join(format!("{incremental}.json"));
        let items = vec![raw.clone(), api_row.clone(), PlaylistItem::default()];
        if incremental {
            write_incremental_playlist_cache_file(
                &path,
                "snapshot".into(),
                PlaylistCacheRows::Replace(items),
                10,
                Some(3),
            )
            .unwrap();
        } else {
            write_cached_playlist(
                path.clone(),
                CachedPlaylist {
                    snapshot: "snapshot".into(),
                    items,
                    total: Some(10),
                    next_offset: Some(3),
                },
            )
            .await
            .unwrap();
        }
        let (cached, appendable) = read_playlist_cache(path).await.unwrap();
        assert_eq!(
            cached.items,
            [
                expected.clone(),
                expected_api.clone(),
                PlaylistItem::default()
            ]
        );
        assert_eq!(cached.snapshot, "snapshot");
        assert_eq!(cached.total, Some(10));
        assert_eq!(cached.next_offset, Some(3));
        assert_eq!(appendable, incremental);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn incremental_checkpoints_append_only_new_rows_and_recover_from_failed_publication() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-incremental-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    let row = |uri: &str| PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            uri: uri.into(),
            ..Track::default()
        })),
        ..PlaylistItem::default()
    };
    let first = vec![row("spotify:track:one"), PlaylistItem::default()];
    let added = row("spotify:track:three");
    write_incremental_playlist_cache_file(
        &path,
        "same".into(),
        PlaylistCacheRows::Replace(first.clone()),
        100,
        Some(50),
    )
    .unwrap();
    let initial = read_playlist_manifest(&path).unwrap();
    assert_eq!(initial.rows, 2);
    assert_eq!(
        initial.bytes as usize,
        serde_json::to_vec(&first).unwrap().len() + 1
    );

    let append = || PlaylistCacheRows::Append {
        previous_rows: 2,
        previous_offset: 50,
        items: vec![added.clone()],
    };
    // An append whose manifest was never published (the app stopped
    // between the rows and the manifest) leaves its rows behind.
    {
        use std::io::Write;
        let mut data = std::fs::OpenOptions::new()
            .append(true)
            .open(playlist_data_path(&path, initial.data_file))
            .unwrap();
        serde_json::to_writer(&mut data, std::slice::from_ref(&added)).unwrap();
        data.write_all(b"\n").unwrap();
    }
    assert_eq!(
        read_incremental_playlist_cache_file(&path).unwrap().items,
        first
    );
    assert_eq!(read_playlist_manifest(&path).unwrap().bytes, initial.bytes);

    write_incremental_playlist_cache_file(&path, "same".into(), append(), 100, Some(75)).unwrap();
    let committed = read_playlist_manifest(&path).unwrap();
    assert_eq!(committed.rows, 3);
    assert_eq!(
        committed.bytes - initial.bytes,
        (serde_json::to_vec(std::slice::from_ref(&added))
            .unwrap()
            .len()
            + 1) as u64,
        "an append writes only its new block, including after a failed publication"
    );
    assert_eq!(
        std::fs::metadata(playlist_data_path(&path, committed.data_file))
            .unwrap()
            .len(),
        committed.bytes
    );
    let restored = read_incremental_playlist_cache_file(&path).unwrap();
    assert_eq!(restored.items, [first, vec![added]].concat());
    assert_eq!(restored.next_offset, Some(75));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn incremental_cache_replaces_changed_snapshot_and_keeps_legacy_reader() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-migration-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    write_cached_playlist(
        path.clone(),
        CachedPlaylist {
            snapshot: "legacy".into(),
            items: vec![PlaylistItem::default()],
            total: Some(10),
            next_offset: Some(5),
        },
    )
    .await
    .unwrap();
    let (cached, appendable) = read_playlist_cache(path.clone()).await.unwrap();
    assert_eq!(cached.snapshot, "legacy");
    assert!(!appendable);

    write_incremental_playlist_cache_file(
        &path,
        "new".into(),
        PlaylistCacheRows::Replace(vec![PlaylistItem::default(); 2]),
        10,
        Some(5),
    )
    .unwrap();
    let old_data = read_playlist_manifest(&path).unwrap().data_file;
    let (cached, appendable) = read_playlist_cache(path.clone()).await.unwrap();
    assert_eq!(cached.snapshot, "new");
    assert!(appendable);
    assert_eq!(
        read_playlist_cache(path.clone())
            .await
            .unwrap()
            .0
            .items
            .len(),
        2
    );

    std::fs::OpenOptions::new()
        .write(true)
        .open(playlist_data_path(&path, old_data))
        .unwrap()
        .set_len(0)
        .unwrap();
    let (cached, appendable) = read_playlist_cache(path.clone()).await.unwrap();
    assert_eq!(cached.snapshot, "legacy");
    assert!(!appendable);

    write_incremental_playlist_cache_file(
        &path,
        "newer".into(),
        PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
        1,
        None,
    )
    .unwrap();
    assert_eq!(
        read_playlist_cache(path.clone()).await.unwrap().0.snapshot,
        "newer"
    );
    assert!(!playlist_data_path(&path, old_data).exists());
    assert_eq!(read_cached_playlist(path).await.unwrap().snapshot, "legacy");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn reopening_a_cache_removes_rows_left_by_an_interrupted_replacement() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-orphan-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    write_incremental_playlist_cache_file(
        &path,
        "current".into(),
        PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
        1,
        None,
    )
    .unwrap();
    let current = read_playlist_manifest(&path).unwrap().data_file;
    let orphan = playlist_data_path(&path, current.wrapping_add(1));
    let blocked = playlist_data_path(&path, current.wrapping_add(2));
    let recoverable = playlist_data_path(&path, current.wrapping_add(3));
    let other_playlist = playlist_data_path(&root.join("other.json"), 1);
    std::fs::write(&orphan, b"unfinished rows").unwrap();
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(&recoverable, b"unfinished rows").unwrap();
    std::fs::write(&other_playlist, b"unrelated rows").unwrap();

    let (cached, appendable) = read_playlist_cache(path.clone()).await.unwrap();
    assert_eq!(cached.snapshot, "current");
    assert!(appendable);
    assert!(
        !orphan.exists(),
        "recovery must remove unreferenced row files"
    );
    assert!(playlist_data_path(&path, current).exists());
    assert!(
        !recoverable.exists(),
        "one failed removal must not stop cleanup"
    );
    assert!(blocked.is_dir());
    assert!(other_playlist.exists());
    std::fs::remove_dir(&blocked).unwrap();

    let before_manifest = root.join("cold.json");
    let orphan = playlist_data_path(&before_manifest, 1);
    std::fs::write(&orphan, b"unfinished first checkpoint").unwrap();
    assert!(read_playlist_cache(before_manifest).await.is_err());
    assert!(
        !orphan.exists(),
        "a crash before the first manifest is recoverable"
    );

    let orphan = playlist_data_path(&path, current.wrapping_add(1));
    std::fs::write(&orphan, b"unfinished rows").unwrap();
    write_incremental_playlist_cache_file(
        &path,
        "next".into(),
        PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
        1,
        None,
    )
    .unwrap();
    assert!(!orphan.exists());
    assert!(!playlist_data_path(&path, current).exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn the_file_reader_accepts_legacy_caches_and_ignores_unknown_fields() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-legacy-read-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        &path,
        b"{\"snapshot\":\"old\",\"items\":[],\"future_field\":true} \n\t",
    )
    .unwrap();

    let cached = read_cached_playlist(path).await.unwrap();

    assert_eq!(cached.snapshot, "old");
    assert!(cached.items.is_empty());
    assert_eq!(cached.total, None);
    assert_eq!(cached.next_offset, None);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn the_file_reader_rejects_missing_corrupt_and_trailing_data() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-invalid-read-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    std::fs::create_dir_all(&root).unwrap();
    assert!(read_cached_playlist(path.clone()).await.is_err());
    for bytes in [
        b"".as_slice(),
        b"{\"snapshot\":\"partial\",\"items\":[",
        b"{\"snapshot\":\"bad utf8: \xff\",\"items\":[]}",
        b"{\"snapshot\":\"missing items\"}",
        b"{\"snapshot\":\"ok\",\"items\":[]}{}",
        b"{\"snapshot\":\"ok\",\"items\":[]}trailing",
    ] {
        std::fs::write(&path, bytes).unwrap();

        assert!(read_cached_playlist(path.clone()).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_new_checkpoint_atomically_replaces_the_previous_one() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    let cached = |snapshot: &str| CachedPlaylist {
        snapshot: snapshot.into(),
        items: Vec::new(),
        total: Some(10_000),
        next_offset: Some(500),
    };

    write_cached_playlist(path.clone(), cached("first"))
        .await
        .unwrap();
    write_cached_playlist(path.clone(), cached("second"))
        .await
        .unwrap();

    let text = tokio::fs::read_to_string(&path).await.unwrap();
    let stored: CachedPlaylist = serde_json::from_str(&text).unwrap();
    assert_eq!(stored.snapshot, "second");
    assert!(crate::util::temporary_files(path.parent().unwrap()).is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn streaming_preserves_the_cache_bytes_and_duplicate_unavailable_rows() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-stream-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    let song = PlayableItem::Track(Track {
        uri: "spotify:track:duplicate".into(),
        name: "Song with \"quotes\", newlines\nand 日本語".into(),
        is_playable: Some(false),
        ..Track::default()
    });
    let rows = [
        PlaylistItem {
            item: Some(song.clone()),
            ..PlaylistItem::default()
        },
        PlaylistItem {
            track: Some(song),
            ..PlaylistItem::default()
        },
        PlaylistItem::default(),
    ];
    let cached = CachedPlaylist {
        snapshot: "unchanged-snapshot".into(),
        items: (0..500).flat_map(|_| rows.clone()).collect(),
        total: Some(2_000),
        next_offset: Some(1_500),
    };
    let expected = serde_json::to_vec(&cached).unwrap();
    assert!(
        expected.len() > 64 * 1024,
        "exercise multiple buffer flushes"
    );

    write_cached_playlist(path.clone(), cached).await.unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes, expected, "existing readers see the identical format");
    let restored = read_cached_playlist(path.clone()).await.unwrap();
    assert_eq!(restored.snapshot, "unchanged-snapshot");
    assert_eq!(restored.items.len(), 1_500);
    for chunk in restored.items.chunks(3) {
        assert_eq!(chunk, rows);
    }
    assert_eq!(restored.total, Some(2_000));
    assert_eq!(restored.next_offset, Some(1_500));
    assert!(crate::util::temporary_files(path.parent().unwrap()).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn failed_checkpoint_keeps_existing_data_and_cleans_only_its_temporary_file() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-playlist-cache-failure-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = root.join("playlist.json");
    let cached = || CachedPlaylist {
        snapshot: "new".into(),
        items: Vec::new(),
        total: Some(0),
        next_offset: None,
    };
    let previous = br#"{"snapshot":"old","items":[]}"#;
    std::fs::create_dir_all(&path).unwrap();
    // A file an older version's interrupted write left is not this
    // write's to remove.
    let stale = path.with_extension("json.tmp");
    std::fs::write(&stale, previous).unwrap();

    // Force final replacement to fail after serialization and flushing.
    std::fs::write(path.join("preserved"), previous).unwrap();
    assert!(write_cached_playlist(path.clone(), cached()).await.is_err());
    assert_eq!(std::fs::read(path.join("preserved")).unwrap(), previous);
    assert_eq!(
        crate::util::temporary_files(&root),
        ["playlist.json.tmp"],
        "discard the failed checkpoint"
    );
    std::fs::remove_dir_all(root).unwrap();
}
