// Pico Link firmware -- the USB audio class accessor (usb_class.h).
#include "tusb.h"

#include "usb_class.h"
#include "usb_descriptors.h"

static pl_uac_mode_t s_uac_mode = PL_UAC2;

void pl_usb_uac_mode_init(pl_uac_mode_t mode) {
    s_uac_mode = (mode == PL_UAC1) ? PL_UAC1 : PL_UAC2;
}

pl_uac_mode_t pl_usb_uac_mode(void) {
    return s_uac_mode;
}

uint16_t pl_usb_uac_speaker_desc_len(void) {
    return s_uac_mode == PL_UAC1 ? PL_UAC1_SPEAKER_DESC_LEN : TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN;
}

uint16_t pl_usb_uac_mic_desc_len(void) {
    return s_uac_mode == PL_UAC1 ? PL_UAC1_MIC_DESC_LEN : TUD_AUDIO_MIC_ONE_CH_DESC_LEN;
}
