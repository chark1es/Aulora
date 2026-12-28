//! M0f's count: many linked files of one person, changed on both sides, while Drive breaks
//! off pages, loses the cursor and an answer, and refuses 20 requests over its quota. At the end
//! each file is compared with a list that Aulora has no part in.
//!
//! 50 of them in each run. `MANY_LINKS=1000` is the number that the plan names.

mod common;

use aulora_drive_sync::LinkState;
use common::{runner::setting, *};
use std::collections::BTreeMap;

/// What Drive refuses over its quota, after how many calls of that kind each time.
const REFUSED: [(Kind, u32, usize); 6] = [
    (Kind::Changes, 1, 3),
    (Kind::Head, 5, 5),
    (Kind::Download, 2, 4),
    (Kind::List, 1, 3),
    (Kind::StartUpload, 1, 3),
    (Kind::Final, 1, 2),
];

/// Run until nothing is due within twenty minutes. Unlike [`World::run`] it looks for new work only
/// once the queue is empty, since that takes longer with each link.
async fn settle(world: &World, links: usize) {
    for _ in 0..links * 100 {
        if world.engine.run_next("worker-a").await.unwrap().is_some() {
            continue;
        }
        world.engine.schedule().await.unwrap();
        if world.engine.run_next("worker-a").await.unwrap().is_some() {
            continue;
        }
        let now = world.clock.now();
        match world.engine.next_due().await.unwrap() {
            Some(at) if at <= now + 20 * MINUTE => world.clock.advance((at - now).max(0)),
            _ => return,
        }
    }
    panic!("the jobs never settled");
}

both!(many_links_end_as_a_list_of_their_own_says, |shared| {
    let count = setting("MANY_LINKS").unwrap_or(50) as usize;
    let mut links = vec![World::single(shared).await];
    while links.len() < count {
        let next = links[0].sibling().await;
        links.push(next);
    }
    let fake = links[0].fake.clone();
    // Several pages for the changes of each round.
    fake.state().page_size = (count / 7).max(7);
    for (kind, skip, times) in REFUSED {
        for _ in 0..times {
            fake.fault(kind, skip, Effect::Fail(Failure::RateLimited));
        }
    }
    assert_eq!(fake.state().faults.len(), 20);
    // A page that breaks off, and two uploads whose answer is lost.
    fake.fault(Kind::Changes, 1, Effect::Fail(Failure::Transport));
    for _ in 0..2 {
        fake.fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    }

    let bytes = |link: &World| fake.head_bytes(&link.drive_file);
    let mut list: BTreeMap<String, Vec<u8>> = links
        .iter()
        .map(|link| (link.drive_file.clone(), bytes(link)))
        .collect();
    assert_eq!(list.len(), count);
    for round in 0..4 {
        for (nth, link) in links.iter().enumerate() {
            let new = |edit: usize| pdf(&format!("synthetic-{round}-{nth}-{edit}"));
            match (nth + round) % 4 {
                0 => {
                    fake.edit(&link.drive_file, &new(0));
                    list.insert(link.drive_file.clone(), new(0));
                }
                // Drive's log names only the last of them.
                1 => {
                    for edit in 0..3 {
                        fake.edit(&link.drive_file, &new(edit));
                    }
                    list.insert(link.drive_file.clone(), new(2));
                }
                2 => {
                    link.save(&new(0)).await;
                    list.insert(link.drive_file.clone(), new(0));
                }
                // Another name or folder: nothing to fetch.
                _ => fake.touch(&link.drive_file),
            }
        }
        match round {
            1 => {
                // Drive no longer knows where Aulora had read to.
                let mut state = fake.state();
                state.oldest_token = state.next_seq;
            }
            2 => links[0].restart().await,
            _ => {}
        }
        links[0].engine.poll().await.unwrap();
        settle(&links[0], count).await;
        // The same changes are asked for again, and there is nothing in them.
        links[0].engine.poll().await.unwrap();
        settle(&links[0], count).await;
    }

    assert!(fake.state().faults.is_empty(), "each of them was met");
    let mut same = 0;
    for link in &links {
        let status = link.status().await;
        let file = &link.drive_file;
        assert_eq!(status.state, LinkState::Active, "{file}: {status:?}");
        assert_eq!(status.drive_revision, fake.head_of(file));
        assert!(
            bytes(link) == list[file],
            "Drive has something else: {file}"
        );
        assert!(
            link.head_bytes().await == list[file],
            "Aulora has something else: {file}"
        );
        same += 1;
    }
    assert_eq!(same, count);
    let first = &links[0];
    let most = "SELECT max(greatest(retries,post_retries,probe_retries))::bigint
                FROM drive_jobs WHERE $1::text<>''";
    let most = first.count(most).await;
    assert!((1..=5).contains(&most), "{most} retries");
    let paused = "SELECT kind||': '||why FROM drive_jobs WHERE state='paused' AND $1::text<>''";
    assert_eq!(first.texts(paused).await, Vec::<String>::new());
    assert_eq!(fake.violations(), Vec::<String>::new());
    // All that has to hold for a link, for fifty of them.
    for link in links.iter().step_by(count.div_ceil(50)) {
        link.check().await;
    }
});
