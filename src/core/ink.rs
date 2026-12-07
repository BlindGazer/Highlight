/// The chosen ink source, not just its current RGB. A custom color can equal a
/// swatch without becoming automatic or changing which option is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InkSelection {
    #[default]
    Automatic,
    Carmine,
    Blue,
    Green,
    Amber,
    Custom([u8; 3]),
}

impl InkSelection {
    /// Ordered swatches; custom color is a separate action, not a swatch.
    pub const SWATCHES: [Self; 5] = [
        Self::Automatic,
        Self::Carmine,
        Self::Blue,
        Self::Green,
        Self::Amber,
    ];

    pub fn rgb(self, light_apps: bool) -> [u8; 3] {
        match self {
            Self::Automatic if light_apps => [0x39; 3],
            Self::Automatic => [0xe6; 3],
            Self::Carmine => [0xbd, 0x34, 0x52],
            Self::Blue => [0x00, 0x67, 0xa6],
            Self::Green => [0x22, 0x82, 0x54],
            Self::Amber => [0xed, 0xaa, 0x19],
            Self::Custom(rgb) => rgb,
        }
    }
}
