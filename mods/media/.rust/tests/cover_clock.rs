//! When a track counts as started: the rule that survives a helper restart.

mod common;

use media_helper::contract::{now_ms, PROTOCOL_V};
use media_helper::cover::CoverState;

fn key(title: &str) -> (String, String, String, String) {
    (title.to_string(), "artist".to_string(), "album".to_string(), "app".to_string())
}

/// A body of this schema, as the helper writes one while a track plays.
fn seed(dir: &std::path::Path, title: &str, started: i64) {
    let body = format!(
        r#"{{"session":true,"title":"{title}","artist":"artist","album":"album","app":"app","started":{started},"v":{PROTOCOL_V}}}"#
    );
    std::fs::write(dir.join("state.json"), body).unwrap();
}

#[test]
fn a_restart_keeps_the_start_of_the_track_it_was_playing() {
    let dir = common::temp_dir("start-restart");
    seed(&dir, "same song", 1_700_000_000_000);
    let mut cover = CoverState::new(&dir);
    cover.note_track(key("same song"));
    assert_eq!(cover.started_ms(), 1_700_000_000_000, "a restart is not a new song");
}

#[test]
fn a_track_met_on_the_first_poll_publishes_no_start() {
    let dir = common::temp_dir("start-first");
    let mut cover = CoverState::new(&dir);
    cover.note_track(key("met mid-song"));
    assert_eq!(cover.started_ms(), 0, "nothing measured this track's beginning");

    // A start on disk belongs to another track: it is not adopted for the first one seen either.
    let seeded = common::temp_dir("start-other");
    seed(&seeded, "the previous song", 1_700_000_000_000);
    let mut cover = CoverState::new(&seeded);
    cover.note_track(key("a different song"));
    assert_eq!(cover.started_ms(), 0);
}

#[test]
fn a_new_track_starts_now() {
    let dir = common::temp_dir("start-new");
    let mut cover = CoverState::new(&dir);
    cover.note_track(key("first"));
    let before = now_ms();
    cover.note_track(key("second"));
    let after = now_ms();
    let started = cover.started_ms();
    assert!(
        (before..=after).contains(&started),
        "a track change is watched, so it starts between {before} and {after}, not {started}"
    );
}
