// "Check controller" (bead pico-link-zj1c.17, design sec 4): a strictly
// read-only look at the ESP32 through the guarded proxy. It issues SYNC,
// READ_REG, SPI_ATTACH, SPI_SET_PARAMS, READ_FLASH_SLOW and (only as the
// fallback) SPI_FLASH_MD5; never an erase or a write.
import { type EspRomClient } from "./client";
import { APP_DESC_LEN, APP_DESC_OFFSET, APP_OFFSET, BOOTLOADER_OFFSET, EspImageError, PARTITION_TABLE_OFFSET, PROJECT_NAME, parseAppDesc, parseControllerVersion } from "./image";
import type { AppDesc, ControllerVersion } from "./image";
import { type Esp32Entry, checkBaudPair } from "./manifest";
import { ESP32_CHIP_MAGIC, EspRomError } from "./protocol";

/** How the installed version was learned. */
export type VersionSource = "app_desc" | "md5" | "none";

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

const isEspRom = (e: unknown): e is EspRomError => e instanceof EspRomError;

function installedFrom(desc: AppDesc): InstalledController {
  return { version: desc.version, projectName: desc.projectName, idfVersion: desc.idfVersion, parsed: parseControllerVersion(desc.version) };
}

/** Image header (32) plus `esp_app_desc_t` (256): enough for the magic and the description. */
const APP_HEAD_LEN = APP_DESC_OFFSET + APP_DESC_LEN;

/**
 * Connects (SYNC, chip, flash attach) and reads what is installed. The caller
 * has put the straps into download mode and puts them back afterwards. Without
 * `bundled` there is no MD5 fallback.
 */
export async function identifyController(client: EspRomClient, bundled?: Esp32Entry): Promise<ControllerIdentity> {
  await client.connect();
  const chipMagic = ESP32_CHIP_MAGIC; // connect() refused anything else
  let boot: Uint8Array;
  let table: Uint8Array;
  let head: Uint8Array;
  try {
    boot = await client.readFlash(BOOTLOADER_OFFSET, 16);
    table = await client.readFlash(PARTITION_TABLE_OFFSET, 16);
    head = await client.readFlash(APP_OFFSET, APP_HEAD_LEN);
  } catch (e) {
    if (!isEspRom(e)) throw e; // a refusal by the proxy or a dead link is not "no READ_FLASH_SLOW"
    return identifyByMd5(client, chipMagic, bundled);
  }
  const appPresent = head[0] !== 0xff; // erased flash reads 0xFF
  const desc = head[0] === 0xe9 ? parseAppDesc(head.subarray(APP_DESC_OFFSET)) : null;
  // Something is there but it carries no description: report it as a foreign image, not as a blank chip.
  const installed: InstalledController | null = desc ? installedFrom(desc) : appPresent ? { version: "", projectName: "", idfVersion: "", parsed: null } : null;
  return {
    chipMagic,
    bootloaderPresent: boot[0] === 0xe9,
    partitionTablePresent: table[0] === 0xaa && table[1] === 0x50,
    appPresent,
    installed,
    source: desc ? "app_desc" : "none",
  };
}

/**
 * READ_FLASH_SLOW is ROM-only and unproven on the ESP32 (design risk): compare
 * each region's MD5 with the bundled release instead. Only "is exactly the
 * bundled one" can be learned that way.
 */
async function identifyByMd5(client: EspRomClient, chipMagic: number, bundled?: Esp32Entry): Promise<ControllerIdentity> {
  const matches = async (offset: number): Promise<boolean> => {
    const seg = bundled?.segments.find((s) => s.offset === offset);
    return seg !== undefined && (await client.flashMd5(offset, seg.size)) === seg.md5;
  };
  const bootloaderPresent = await matches(BOOTLOADER_OFFSET);
  const partitionTablePresent = await matches(PARTITION_TABLE_OFFSET);
  const app = await matches(APP_OFFSET);
  return {
    chipMagic,
    bootloaderPresent,
    partitionTablePresent,
    appPresent: app,
    installed: app && bundled ? { version: bundled.version, projectName: PROJECT_NAME, idfVersion: bundled.idf, parsed: parseControllerVersion(bundled.version) } : null,
    source: app ? "md5" : "none",
    md5MatchesBundled: app,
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
