import { readFile, stat } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, isAbsolute, join, resolve, sep } from "node:path";

export async function installedElectronPath(appRoot) {
  const require = createRequire(join(appRoot, "package.json"));
  const root = dirname(require.resolve("electron/package.json"));
  const name = (await readFile(join(root, "path.txt"), "utf8")).trim();
  const distribution = process.env.ELECTRON_OVERRIDE_DIST_PATH || join(root, "dist");
  if (!name || isAbsolute(name) || name.split(sep).includes("..") || name.split("/").includes("..")) {
    throw new Error("Invalid installed Electron executable marker.");
  }
  const executable = resolve(distribution, name);
  if (!(await stat(executable)).isFile()) throw new Error("Installed Electron executable must be a file.");
  return executable;
}
