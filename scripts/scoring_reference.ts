// Reference oracle for the Flint port of phonescout scoring core
// (curves.ts + blend.ts). Prints one line per test case in the same shape
// the Flint port prints: `fname|arg1|arg2|...=result`.
//
//   bun scripts/scoring_reference.ts
//
// The TypeScript originals are the authority. A case the Flint port disagrees
// on is a port that is wrong, not a test that needs updating.

import {
  clamp,
  curve,
  perfScore,
  memoryScore,
  displayScore,
  batteryScore,
  cameraScore,
  extrasScore,
} from "/home/anas/Projects/phonescout/src/core/scoring/curves.ts";
import {
  trustScore,
  computeConfidence,
  computeDealScore,
  blendTotal,
  median,
  valueScore,
} from "/home/anas/Projects/phonescout/src/core/scoring/blend.ts";

const PANEL_SCORE: Record<string, number> = {
  AMOLED: 100,
  pOLED: 100,
  "PLS LCD": 55,
  "IPS LCD": 55,
  "TFT LCD": 40,
};

function panelScore(panel: string): number {
  return PANEL_SCORE[panel] ?? 50;
}

function show(name: string, value: number): void {
  console.log(`${name}=${value.toFixed(6)}`);
}

function showInt(name: string, value: number): void {
  console.log(`${name}=${value}`);
}

// ---- clamp ----
show("clamp|50|0|100", clamp(50, 0, 100));
show("clamp|150|0|100", clamp(150, 0, 100));
show("clamp|-20|0|100", clamp(-20, 0, 100));

// ---- curve (RAM) ----
const RAM_POINTS = [
  [2, 10], [4, 35], [6, 60], [8, 80], [12, 95], [16, 100],
] as [number, number][];
for (const v of [2, 4, 6, 8, 12, 16, 1, 20, 5]) {
  show(`curve|ram|${v}`, curve(v, RAM_POINTS));
}
// ---- curve (storage) ----
const STORAGE_POINTS = [
  [32, 10], [64, 35], [128, 65], [256, 85], [512, 97], [1024, 100],
] as [number, number][];
for (const v of [32, 64, 128, 256, 512, 1024, 100]) {
  show(`curve|storage|${v}`, curve(v, STORAGE_POINTS));
}
// ---- perf score ----
show("perf|150000", perfScore(150000) ?? -1);
show("perf|2200000", perfScore(2200000) ?? -1);
show("perf|null", perfScore(null) ?? -1);
// ---- memory score ----
const memBoth = {
  ramGb: 8, storageGb: 256, batteryMah: null, chargingW: null,
  panel: null, refreshHz: null, resolution: null,
  mainCameraMp: null, ultraWideMp: null, teleMp: null,
  aperture: null, ois: null, has5g: null, ipRating: null, nfc: null,
  osUpgrades: null,
};
show("memory|8gb|256gb", memoryScore(memBoth) ?? -1);
const memRamOnly = { ...memBoth, ramGb: 12, storageGb: null };
show("memory|12gb|none", memoryScore(memRamOnly) ?? -1);
const memNone = { ...memBoth, ramGb: null, storageGb: null };
show("memory|none|none", memoryScore(memNone) ?? -1);
// ---- display score ----
const dispAmoled = {
  ...memNone, panel: "AMOLED", refreshHz: 120, resolution: "QHD+",
};
show("display|amoled|120|QHD+", displayScore(dispAmoled) ?? -1);
const dispLcd = {
  ...memNone, panel: "IPS LCD", refreshHz: 60, resolution: "FHD+",
};
show("display|lcd|60|FHD+", displayScore(dispLcd) ?? -1);
show("display|none|none|none", displayScore(memNone) ?? -1);
// ---- battery score ----
const batt500033 = { ...memNone, batteryMah: 5000, chargingW: 33 };
show("battery|5000|33w", batteryScore(batt500033) ?? -1);
show("battery|none|none", batteryScore(memNone) ?? -1);
// ---- camera score ----
const cam50ois = {
  ...memNone, mainCameraMp: 50, aperture: 1.8, ois: true,
};
show("camera|50mp|ois|f1.8", cameraScore(cam50ois) ?? -1);
show("camera|none|none|none", cameraScore(memNone) ?? -1);
// ---- extras score ----
const extAll = {
  ...memNone, has5g: true, ipRating: "IP68", nfc: true, osUpgrades: null,
};
show("extras|all|4", extrasScore(extAll) ?? -1);
const extNone = { ...memNone, has5g: null, ipRating: null, nfc: null, osUpgrades: null };
show("extras|none", extrasScore(extNone) ?? -1);

// ---- trustScore ----
show("trust|4.5|100|45", trustScore(4.5, 100, 45) ?? -1);
show("trust|5.0|500|45", trustScore(5.0, 500, 45) ?? -1);
show("trust|null|100|45", trustScore(null, 100, 45) ?? -1);
show("trust|3.0|1000|45", trustScore(3.0, 1000, 45) ?? -1);
show("trust|5.0|null|45", trustScore(5.0, null, 45) ?? -1);

// ---- computeConfidence ----
// Signature: computeConfidence(imputedWeight, {specCompleteness, rating, kbConfidence})
show("conf|0.0|100|4.5|high", computeConfidence(0.0, { specCompleteness: 100, rating: 4.5, kbConfidence: "high" }));
show("conf|1.0|0|null|none", computeConfidence(1.0, { specCompleteness: 0, rating: null, kbConfidence: "none" }));
show("conf|0.5|50|null|medium", computeConfidence(0.5, { specCompleteness: 50, rating: null, kbConfidence: "medium" }));

// ---- computeDealScore ----
// Wrapper: Flint port takes individual fields instead of a Candidate object.
function dealScore(discountPct: number | null, mrp: number | null, offerCount: number, minOfferPrice: number, bestPrice: number, medPrice: number | null): number {
  const c: any = {
    best: { discountPct, mrp, price: bestPrice },
    offers: offerCount > 1 ? [{ price: minOfferPrice }, { price: bestPrice }] : [{ price: bestPrice }],
  };
  return computeDealScore(c, medPrice, undefined);
}

showInt("deal|20|1000|3|900|900|1000", dealScore(20, 1000, 3, 900, 900, 1000));
showInt("deal|60|1000|2|950|950|null", dealScore(60, 1000, 2, 950, 950, null));
showInt("deal|null|null|1|100|100|null", dealScore(null, null, 1, 100, 100, null));
showInt("deal|30|2000|3|1400|1400|1500", dealScore(30, 2000, 3, 1400, 1400, 1500));

// ---- median ----
show("median|1,2,3", median([1, 2, 3]) ?? -1);
show("median|1,2,3,4", median([1, 2, 3, 4]) ?? -1);
show("median|empty", median([]) ?? -1);
show("median|single", median([5]) ?? -1);
show("median|3,1,3,1,3", median([3, 1, 3, 1, 3]) ?? -1);

// ---- valueScore ----
show("vscore|2|1,2,3|0", valueScore(2, [1, 2, 3], 0));
show("vscore|2|1,2,3|1", valueScore(2, [1, 2, 3], 1));
show("vscore|1|1,2,3|0", valueScore(1, [1, 2, 3], 0));

// ---- blendTotal ----
show("blend|ceiling|80|4.5|30|50|0", blendTotal({ bargain: false, corroboratedSpec: 80, trust: 4.5, valueScore: 30, dealScore: 50 }));
show("blend|bargain|70|null|90|40|1", blendTotal({ bargain: true, corroboratedSpec: 70, trust: null, valueScore: 90, dealScore: 40 }));
show("blend|ceiling|null|50|10|0", blendTotal({ bargain: false, corroboratedSpec: 50, trust: null, valueScore: 10, dealScore: 0 }));
