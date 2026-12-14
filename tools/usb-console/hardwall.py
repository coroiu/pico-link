"""Hard wall-clock self-kill for the USB console tools.

A libusb/IOKit call can block past its own timeout while the process holds the
CDC-Data interface, which locks every other tool off the bus. A loop deadline
cannot interrupt that; a daemon thread calling os._exit() can (ctypes drops the
GIL), and the kernel releases the claim when the process dies. Same technique
as cdc_reader.py --max-seconds (bead pico-link-okx).
"""
import os
import sys
import threading
import time

EXIT_HARD_WALL = 75


def arm(seconds):
    """Kill this process with exit code 75 after `seconds`. <= 0 disables."""
    if seconds is None or seconds <= 0:
        return

    def _hard_wall():
        time.sleep(seconds)
        try:
            sys.stderr.write(
                f"\n# HARD WALL: {seconds:.1f}s elapsed, main thread did not exit "
                f"(most likely blocked inside libusb). os._exit({EXIT_HARD_WALL}).\n"
            )
            sys.stderr.flush()
        except Exception:
            pass
        os._exit(EXIT_HARD_WALL)

    threading.Thread(target=_hard_wall, daemon=True, name="hardwall").start()
