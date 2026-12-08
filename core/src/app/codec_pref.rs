//! The per-headphone codec choice (bead `pico-link-2tc2.13`).
//!
//! Ids mirror `firmware/src/codec_table.h`'s `PL_CODEC_ID_*`: they are flash,
//! wire and backup ABI, never renumbered. A device's offered set is a bit
//! mask with bit `id` set for each codec both it and this board support.

/// "No pin": the firmware's own preference order decides.
pub(crate) const CODEC_AUTOMATIC: u8 = 0;
pub(crate) const CODEC_SBC: u8 = 1;
pub(crate) const CODEC_LDAC: u8 = 2;
pub(crate) const CODEC_APTX: u8 = 3;
pub(crate) const CODEC_APTX_HD: u8 = 4;
/// Highest id this build knows.
pub(crate) const CODEC_ID_MAX: u8 = CODEC_APTX_HD;

/// Automatic order, `codec_table.c`'s `PL_CODECS`.
pub(crate) const CODEC_PREFERENCE: [u8; 4] = [CODEC_LDAC, CODEC_APTX_HD, CODEC_APTX, CODEC_SBC];

/// The codec table row's `display_name`, `None` for Automatic or an id this
/// build does not know.
pub(crate) fn codec_name(id: u8) -> Option<&'static str> {
    match id {
        CODEC_SBC => Some("SBC"),
        CODEC_LDAC => Some("LDAC"),
        CODEC_APTX => Some("aptX"),
        CODEC_APTX_HD => Some("aptX HD"),
        _ => None,
    }
}

pub(crate) fn codec_offered(mask: u8, id: u8) -> bool {
    id != CODEC_AUTOMATIC && id <= CODEC_ID_MAX && mask & (1 << id) != 0
}

/// What a connect would negotiate: the pin if offered, else the first
/// offered codec in automatic order. `None` while the offered set is unknown.
pub(crate) fn effective_codec(pin: u8, mask: u8) -> Option<u8> {
    if codec_offered(mask, pin) {
        return Some(pin);
    }
    CODEC_PREFERENCE.into_iter().find(|&id| codec_offered(mask, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: u8 = 0b1_1110;

    #[test]
    fn automatic_and_a_missing_pin_follow_the_preference_order() {
        assert_eq!(effective_codec(CODEC_AUTOMATIC, ALL), Some(CODEC_LDAC));
        assert_eq!(effective_codec(CODEC_SBC, ALL), Some(CODEC_SBC));
        assert_eq!(effective_codec(CODEC_APTX, 1 << CODEC_SBC), Some(CODEC_SBC), "pinned but not offered");
        assert_eq!(effective_codec(CODEC_APTX, 0), None);
    }
}
