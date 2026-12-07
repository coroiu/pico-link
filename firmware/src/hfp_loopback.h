// Debug-remote SCO loopback (headset mic -> headset speaker), to re-prove the
// HFP audio path. Custom board + PL_DEBUG_REMOTE only. Console commands
// "SCO START", "SCO START CVSD", "SCO STOP".
#ifndef PL_HFP_LOOPBACK_H
#define PL_HFP_LOOPBACK_H

#include <stdbool.h>

// Run-loop setup, once, before HCI power-on.
void pl_hfp_loopback_init(void);
// Command text after "SCO ". Thread context; only stages the request.
bool pl_hfp_loopback_command(const char *arg);

#endif
