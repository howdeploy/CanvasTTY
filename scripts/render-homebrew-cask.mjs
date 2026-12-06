import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
import { basename } from "node:path";

const [tag, dmg] = process.argv.slice(2);
if (!/^v\d+\.\d+\.\d+(?:-hotfix\.\d+)?$/u.test(tag ?? "")) {
  throw new Error("Expected a stable release tag: vX.Y.Z or vX.Y.Z-hotfix.N");
}
const version = tag.slice(1);
const asset = `CanvasTTY-${version}-mac-arm64.dmg`;
if (!dmg || basename(dmg) !== asset) throw new Error(`Expected release asset ${asset}`);
const info = await stat(dmg);
if (!info.isFile() || info.size === 0) throw new Error(`Empty or invalid release asset: ${asset}`);

const hash = createHash("sha256");
for await (const chunk of createReadStream(dmg)) hash.update(chunk);

process.stdout.write(`cask "canvastty" do
  version "${version}"
  sha256 "${hash.digest("hex")}"

  url "https://github.com/howdeploy/CanvasTTY/releases/download/${tag}/${asset}"
  name "CanvasTTY"
  desc "Visual workspace for terminal sessions and coding agents"
  homepage "https://github.com/howdeploy/CanvasTTY"

  auto_updates true
  depends_on macos: :monterey
  depends_on arch: :arm64

  app "CanvasTTY.app"
end
`);
