// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use std::{sync::Arc, time::Instant};

#[test]
#[ignore = "offline 30 MiB activation benchmark; run in release with --ignored --nocapture --test-threads=1"]
fn measure_v5_activation_with_thirty_mib_of_statistics() {
    let mut samples = Vec::new();
    for round in 1..=3 {
        let dir = Fixture::new();
        let mut seed = dir.seed_v5(1);
        seed.current_item = Some(song("current"));
        seed.playlist = vec![song("a"), song("b")];
        let accounts = &mut seed.stats_v2.as_mut().unwrap().accounts;
        let rows = &mut Arc::make_mut(accounts.get_mut("42").unwrap()).draft;
        let template = rows.values().next().unwrap().clone();
        let count = 30 * RECORD_CHUNK_BYTES / (serde_json::to_vec(&template).unwrap().len() + 1);
        for n in 2..=count {
            let mut event = template.clone();
            event.event_id = format!("22222222-0000-4000-8000-{n:012}");
            rows.insert(event.event_id.clone(), event);
        }
        assert_eq!(rows.len(), count);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.save(seed.clone()).unwrap();
        let old = dir.manifest();
        let (archive, bytes) = tree::archive(&dir.dir(), None, &archive_files(&old)).unwrap();
        assert_eq!(old.schema_version, 5);
        assert!(
            (29 * 1024 * 1024..=31 * 1024 * 1024).contains(&bytes),
            "{bytes}"
        );

        let start = Instant::now();
        let version = db.enable_local_videos(&seed).unwrap();
        let elapsed = start.elapsed();
        eprintln!(
            "v5->v{version}, run={round}, rows={count}, bytes={bytes}, parts={}, elapsed={elapsed:?}",
            old.records["stats_v2"].len()
        );
        samples.push(elapsed);
        assert_eq!(version, 8);
        assert!(db.load().unwrap().as_ref() == Some(&seed));
        assert_eq!(
            tree::data_tree(&permanent(&dir), None, false).unwrap(),
            archive
        );
    }
    samples.sort();
    eprintln!("v5->v8, median={:?}", samples[1]);
}
