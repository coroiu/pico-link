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

/// Why the live link is on a lesser codec than the one wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FallbackWhy {
    /// The headphones do not offer the wanted codec.
    NotOffered(&'static str),
    /// Offered, but the link did not use it, for a reason core cannot see.
    NotNegotiated(&'static str),
}

impl FallbackWhy {
    /// The Home qualifier: short enough to sit beside the codec word.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Self::NotOffered(_) => "Not offered",
            Self::NotNegotiated(_) => "Not negotiated",
        }
    }

    /// The why page's sentence, broken by hand to fit a row.
    pub(crate) fn detail(self) -> alloc::vec::Vec<alloc::string::String> {
        use alloc::format;
        match self {
            Self::NotOffered(name) => alloc::vec![format!("The headphones don't"), format!("support {name}.")],
            Self::NotNegotiated(name) => alloc::vec![format!("{name} is supported but"), format!("this link did not use it.")],
        }
    }
}

/// The fallback state of the live link, or `None` when it is on the wanted
/// codec, in voice mode (an A2DP fallback says nothing about the voice
/// link), or when there is not enough to say.
///
/// Inferred in core: the wanted codec is the device's pin, else LDAC (top
/// of the automatic order, flagged only when offered but unused); the offered set is `PairedDevice::codecs`.
/// Firmware reports no reason yet (`codec_fallback_reason` ships 0). An
/// unknown offered set (`0`) says nothing: never a guess.
pub(crate) fn fallback_reason(model: &super::BtModel) -> Option<FallbackWhy> {
    if matches!(model.voice, super::VoiceState::On(_)) {
        return None;
    }
    let codec = model.connected_codec.as_ref()?;
    let device = model.paired.iter().find(|d| d.addr == codec.addr)?;
    if device.codecs == 0 {
        return None;
    }
    let wanted = if device.codec_id == CODEC_AUTOMATIC { CODEC_LDAC } else { device.codec_id };
    let wanted_name = codec_name(wanted)?;
    if codec.word == wanted_name {
        return None;
    }
    if codec_offered(device.codecs, wanted) {
        return Some(FallbackWhy::NotNegotiated(wanted_name));
    }
    // Automatic takes the best the headphones offer: an SBC-only pair on
    // SBC is not degraded, so never nag it. Only a pin can be "not offered".
    (device.codec_id != CODEC_AUTOMATIC).then_some(FallbackWhy::NotOffered(wanted_name))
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
