//! The timeline arithmetic: what the body says about where the player is.

use media_helper::session::clock;

const TICKS_PER_S: i64 = 10_000_000;
const EPOCH_OFFSET_TICKS: i64 = 116_444_736_000_000_000;

#[test]
fn a_playing_track_carries_seconds_and_anchors_its_clock() {
    let updated = EPOCH_OFFSET_TICKS + 1_700_000_000 * TICKS_PER_S;
    let (pos, dur, pos_at, anchored) = clock(425_000_000, 2_002_500_000, updated);
    assert_eq!(pos, 42.5);
    assert_eq!(dur, 200.25);
    assert_eq!(pos_at, 1_700_000_000_000, "the player's own timestamp, in Unix ms");
    assert!(anchored, "a timeline with a position and an end is a clock");
}

#[test]
fn a_timeline_less_player_is_not_anchored() {
    // Some browser players report metadata and a playback state but never a position: the timeline
    // is the all-zero one, and an end time alone does not make it a clock.
    assert_eq!(clock(0, 0, 0), (0.0, 0.0, 0, false));
    let (_, dur, _, anchored) = clock(0, 200 * TICKS_PER_S, 0);
    assert_eq!(dur, 200.0);
    assert!(!anchored, "no timestamp and no position is not a known position");
}

#[test]
fn the_epoch_survives_the_round_trip() {
    // Guards the 1601-to-1970 conversion: a whole second of ticks lands on that second's Unix ms.
    let (_, _, pos_at, _) = clock(TICKS_PER_S, 10 * TICKS_PER_S, EPOCH_OFFSET_TICKS);
    assert_eq!(pos_at, 0, "1601 plus the offset is 1970 exactly");

    let (pos, _, _, _) = clock(12_345_678, 0, 0);
    assert_eq!(pos, 1.23, "seconds keep two decimals, like the reference");
}
