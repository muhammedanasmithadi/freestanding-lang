/**
 * The reference side of the ported-module gate.
 *
 * This script imports the real TypeScript module from /home/anas/Projects,
 * runs it over the same corpus the Flint port runs over, and prints one line
 * per input in the shared format. The Flint port must print the same bytes.
 *
 *   node scripts/ts-reference.mjs                    # print the reference
 *   node scripts/ts-reference.mjs > /tmp/want.txt   # compare against Flint
 */

import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const modulePath = "/home/anas/Projects/gst-validator/src/gst.js";
const gst = await import(modulePath);

/** Every input the two sides run over, in order. */
const CORPUS = [
  "09AAFCN9008F1ZE",
  "09ABICS2568K1ZQ",
  "27AAECE1935G1ZX",
  " 09aafcn9008f1ze ",
  "",
  "short",
  "09AAFCN9008F1Z",
  "00AAFCN9008F1ZE",
  "39AAFCN9008F1ZE",
  "9AAAFCN9008F1ZE",
  "09AAA1CN9008F1ZE",
  "09AAFCN9008F1YE",
  "09AAFCN9008F1Z1",
  "07AAFCN9008F1ZE",
  "24AAFCN9008F1ZE",
  "24ABICS2568K1ZV",
  "10AAACB8173F1ZW",
  "33AAAFF7015M1ZL",
];

/**
 * The reason each verdict carries, as one stable number, so both sides print
 * the same line for the same verdict.
 *   0 valid, 1 empty, 2 length, 3 state, 4 PAN shape, 5 entity, 6 fixed char,
 *   7 checksum, 8 not in the charset
 */
function reasonCode(reason) {
  if (reason === null) return 0;
  if (reason === "Empty GSTIN") return 1;
  if (reason.startsWith("Must be 15 characters")) return 2;
  if (reason.startsWith("State code must be two digits")) return 3;
  if (reason.startsWith("Invalid state code")) return 3;
  if (reason.startsWith("PAN portion has invalid shape")) return 4;
  if (reason.startsWith("Entity character invalid")) return 5;
  if (reason.startsWith("14th character must be")) return 6;
  if (reason.startsWith("Checksum mismatch")) return 7;
  return 8;
}

/** The value the checksum function produces, as a byte code, or -1. */
function checksumCode(gstin) {
  if (gstin.length !== 15) return -1;
  const prefix = gstin.slice(0, 14);
  for (const ch of prefix) {
    if (!"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".includes(ch)) return -1;
  }
  return gst.checksum(prefix).charCodeAt(0);
}

for (const input of CORPUS) {
  const result = gst.validate(input);
  const code = reasonCode(result.reason);
  const checksum = checksumCode(result.gstin);
  process.stdout.write(
    `${result.valid ? 1 : 0} ${code} ${checksum} ${result.gstin.length} ${result.stateCode === null ? -1 : result.stateCode.charCodeAt(0)} ${result.entity === null ? -1 : result.entity.charCodeAt(0)} ${result.checksum === null ? -1 : result.checksum.charCodeAt(0)}\n`
  );
}