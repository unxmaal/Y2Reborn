use super::ends_start;

#[test]
fn a_start_without_a_picture_ends() {
    for headless in [false, true] {
        for presented in [false, true] {
            for graphics in [false, true] {
                assert_eq!(
                    ends_start(headless, presented, graphics),
                    (headless, presented, graphics) == (false, false, false),
                    "headless {headless}, presented {presented}, graphics {graphics}"
                );
            }
        }
    }
}
