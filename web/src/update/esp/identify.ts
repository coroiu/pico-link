// "Check controller" (bead pico-link-zj1c.17, design sec 4): a strictly
// read-only look at the ESP32 through the guarded proxy. It issues SYNC,
// READ_REG, SPI_ATTACH, SPI_SET_PARAMS and SPI_FLASH_MD5; never an erase or a
// write, and no flash read (the ESP32 ROM has none).
import { type EspRomClient } from "./client";
import { APP_OFFSET, BOOTLOADER_OFFSET, EspImageError, PARTITION_TABLE_OFFSET, PROJECT_NAME, parseControllerVersion } from "./image";
import type { ControllerVersion } from "./image";
import { md5Hex } from "./md5";
import { type Esp32Entry, checkBaudPair } from "./manifest";
import { ESP32_CHIP_MAGIC } from "./protocol";

/** How the installed version was learned. */
export type VersionSource = "md5" | "none";

export interface InstalledController {
  /** The raw `esp_app_desc_t.version`, e.g. `pl-ctrl 1.1.0 b3000000 sco1`. */
  version: string;
  projectName: string;
  idfVersion: string;
  /** Null when the version string is not a Pico Link one. */
  parsed: ControllerVersion | null;
}

export interface ControllerIdentity {
  chipMagic: number;
  /** 0xE9 at 0x1000: a second-stage bootloader image starts there (MD5 fallback: equals the bundled one). */
  bootloaderPresent: boolean;
  /** 0xAA50 at 0x8000. */
  partitionTablePresent: boolean;
  /** The first byte at 0x10000 is not erased-flash 0xFF. Only meaningful when the version was read. */
  appPresent: boolean;
  /** Null when the app description could not be read. */
  installed: InstalledController | null;
  source: VersionSource;
  /** Set only by the MD5 fallback: the app region equals the bundled app byte for byte. */
  md5MatchesBundled?: boolean;
}

export type ControllerVerdict =
  /** Installed version is the bundled one. */
  | "current"
  /** A Pico Link controller, but not the bundled version. */
  | "different"
  /** A Pico Link controller whose baud token is not the board firmware's: Bluetooth cannot work. */
  | "baud-mismatch"
  /** An app image that is not ours. */
  | "foreign"
  /** No app image at all (blank flash). */
  | "empty"
  /** Present, but the version could not be read. */
  | "unknown";

export interface ControllerReport {
  identity: ControllerIdentity;
  verdict: ControllerVerdict;
  installedVersion?: string;
  bundledVersion?: string;
  /** Why the bundled release cannot be offered (baud pair), if so. */
  bundledProblem?: string;
}

/** Region size to hash when the bundle has no segment for it (blank check only). */
const BLANK_PROBE_LEN = 4096;

type RegionState = "bundled" | "empty" | "other";

/**
 * Connects (SYNC, chip, flash attach) and classifies each region by MD5 only.
 * The real ESP32 ROM has no flash-read command (READ_FLASH_SLOW is ESP8266-only
 * and the board proxy would refuse its framing), but SPI_FLASH_MD5 works.
 * Per region: equals the bundled segment => "bundled"; equals all-0xFF of the
 * same length => "empty"; anything else => "other". A version is reported only
 * when the app matches the bundle. The caller has put the straps into download
 * mode and puts them back afterwards.
 */
export async function identifyController(client: EspRomClient, bundled?: Esp32Entry): Promise<ControllerIdentity> {
  await client.connect();
  const chipMagic = ESP32_CHIP_MAGIC; // connect() refused anything else
  const classify = async (offset: number): Promise<RegionState> => {
    const seg = bundled?.segments.find((s) => s.offset === offset);
    const len = seg?.size ?? BLANK_PROBE_LEN;
    const got = await client.flashMd5(offset, len);
    if (seg && got === seg.md5) return "bundled";
    return got === md5Hex(new Uint8Array(len).fill(0xff)) ? "empty" : "other";
  };
  const boot = await classify(BOOTLOADER_OFFSET);
  const table = await classify(PARTITION_TABLE_OFFSET);
  const app = await classify(APP_OFFSET);
  return {
    chipMagic,
    bootloaderPresent: boot !== "empty",
    partitionTablePresent: table !== "empty",
    appPresent: app !== "empty",
    installed: app === "bundled" && bundled ? { version: bundled.version, projectName: PROJECT_NAME, idfVersion: bundled.idf, parsed: parseControllerVersion(bundled.version) } : null,
    source: app === "bundled" ? "md5" : "none",
    // Undefined means a blank app region (compareController: "empty"); false means something else is there ("unknown").
    ...(app === "empty" ? {} : { md5MatchesBundled: app === "bundled" }),
  };
}

const semverOf = (v: string): string => parseControllerVersion(v)?.semver ?? v;

/**
 * Pure comparison with the release. `rpHciBaud` is the baud rate of the board
 * firmware that goes with `bundled`; the baud pair of the release is checked
 * here (checkBaudPair) so that an update is never offered for a mismatched pair.
 */
export function compareController(identity: ControllerIdentity, bundled: Esp32Entry | undefined, rpHciBaud: number | undefined): ControllerReport {
  const report = (verdict: ControllerVerdict): ControllerReport => {
    const out: ControllerReport = { identity, verdict };
    if (identity.installed) out.installedVersion = identity.installed.version;
    if (bundled) {
      out.bundledVersion = bundled.version;
      try {
        checkBaudPair(rpHciBaud, bundled);
      } catch (e) {
        if (e instanceof EspImageError) out.bundledProblem = e.message;
      }
    }
    return out;
  };
  const { installed } = identity;
  if (!installed) return report(identity.md5MatchesBundled === undefined ? "empty" : "unknown");
  if (installed.projectName !== PROJECT_NAME || !installed.parsed) return report("foreign");
  if (rpHciBaud !== undefined && installed.parsed.hciBaud !== rpHciBaud) return report("baud-mismatch");
  if (bundled && (installed.version === bundled.version || installed.parsed.semver === semverOf(bundled.version)) && installed.parsed.hciBaud === bundled.hciBaud && installed.parsed.sco === bundled.sco) {
    return report("current");
  }
  return report("different");
}
