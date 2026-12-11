import { readFileSync } from "node:fs";

const root = new URL("../../", import.meta.url);
const cargoLock = readFileSync(new URL("src-tauri/Cargo.lock", root), "utf8");
const pairs = [
  ["@tauri-apps/api", "tauri"],
  ["@tauri-apps/plugin-dialog", "tauri-plugin-dialog"],
];

for (const [npmPackage, crate] of pairs) {
  const manifest = new URL(`node_modules/${npmPackage}/package.json`, root);
  const { version: npmVersion } = JSON.parse(readFileSync(manifest, "utf8"));
  const lockedPackage = new RegExp(`^name = "${crate}"\\r?\\nversion = "([^"]+)"`, "m");
  const rustVersion = cargoLock.match(lockedPackage)?.[1];
  const npmMinor = npmVersion.split(".", 2).join(".");
  const rustMinor = rustVersion?.split(".", 2).join(".");

  if (npmMinor !== rustMinor) {
    console.error(
      `${npmPackage} ${npmVersion} must match the major and minor version of ${crate} (${rustVersion ?? "missing in Cargo.lock"}).`,
    );
    process.exitCode = 1;
  }
}
