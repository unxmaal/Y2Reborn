/// The music's loudness in three bands as heard now, each 0 (silence) to 1
/// (loud): the playing wave moves with it (Beta 8.38).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
}
