use crate::fatal_record;

#[test]
fn the_last_record_names_the_reason() {
    for (error, reason, message) in [
        ("screen: no KMS device", "screen", "no KMS device"),
        ("Y2DATA is not ready", "other", "Y2DATA is not ready"),
        ("the screen: is gone", "other", "the screen: is gone"),
    ] {
        let written = serde_json::to_string(&fatal_record(error)).unwrap();
        let expected = [
            r#"{"event":"fatal","level":"ERROR""#.to_owned(),
            format!(r#","message":"{message}","reason":"{reason}""#),
            r#","subsystem":"startup"}"#.to_owned(),
        ];
        assert_eq!(written, expected.concat());
    }
}
