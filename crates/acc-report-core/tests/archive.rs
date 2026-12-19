//! Exercise the public API as a host would, without the desktop application.
use acc_report_core::incidents::{Archive, Status};

#[test]
fn desktop_archive_round_trip_preserves_report_and_camera_identity() {
    let source = serde_json::json!({
        "automatic":true,"disable_replay_detection":false,"replay_folder":"replays",
        "races":[{
            "title":"LFM 123456 · Split 2","me":12,"offset_ms":-250,
            "names":{"12":"Driver A","45":"Driver B"},
            "entry":{"key":[123456,2],"names":{"44":"Linked B"},"corrections":{"45":44}},
            "car_ids":{"12":1001,"45":1002},"replay_file":"fixture",
            "items":[{"ms":147050,"cars":[12,45],"source":null,"replay":true,
                "message":"","lap":3,"status":"Recorded","note":"check","video":"clip.mkv"}]
        }]
    });
    let data: Archive = serde_json::from_value(source.clone()).unwrap();
    let race = &data.races[0];
    assert_eq!(race.plan(&[0]), Some(([12, 45], vec![146800.])));
    assert_eq!(race.entry.report(45), 44);
    assert_eq!(race.car_ids[&45], 1002);
    assert_eq!(race.items[0].status, Status::Recorded);
    assert_eq!(serde_json::to_value(data).unwrap(), source);
}
