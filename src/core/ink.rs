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
        Self::Amber,
        Self::Green,
        Self::Blue,
    ];

    pub fn rgb(self, light_apps: bool) -> [u8; 3] {
        match self {
            Self::Automatic if light_apps => [0x39; 3],
            Self::Automatic => [0xe6; 3],
            // Approved 3.4-r3 palette; the chip and the next stroke share its RGB.
            Self::Carmine => [0xca, 0x35, 0x38],
            Self::Blue => [0x24, 0x69, 0xbf],
            Self::Green => [0x27, 0x83, 0x45],
            Self::Amber => [0xd6, 0x8b, 0x04],
            Self::Custom(rgb) => rgb,
        }
    }
}
