import { randomUUID } from "node:crypto";
import { createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { browserHudFixtureHtml } from "./lib/browser-hud-fixture.mjs";

const [option, input] = process.argv.slice(2);
if (option !== undefined && (option !== "--video" || !input || process.argv.length !== 4)) {
  throw new Error("Usage: node scripts/browser-hud-fixture.mjs [--video /path/to/local.mp4]");
}
const video = input ? resolve(input) : undefined;
const source = video ? await stat(video) : undefined;
if (source && (!source.isFile() || source.size === 0)) throw new Error("The local video must be a nonempty file");
const route = video ? `/${randomUUID()}/` : "/";
const server = createServer((request, response) => {
  if (request.method !== "GET" && request.method !== "HEAD") {
    response.writeHead(405, { allow: "GET, HEAD" }).end();
    return;
  }
  const path = request.url?.split("?")[0];
  if (path === route) {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" });
    response.end(browserHudFixtureHtml({ localVideo: !!video }));
    return;
  }
  if (path !== `${route}video.mp4` || !video || !source) {
    response.writeHead(404).end();
    return;
  }
  const headers = {
    "content-type": "video/mp4", "accept-ranges": "bytes", "cache-control": "no-store",
    "cross-origin-resource-policy": "same-origin"
  };
  const range = request.headers.range;
  let start = 0;
  let end = source.size - 1;
  if (range) {
    const match = /^bytes=(\d+)-(\d*)$/.exec(range);
    if (match) {
      start = Number(match[1]);
      end = match[2] ? Math.min(end, Number(match[2])) : end;
    }
    if (!match || !Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start >= source.size || end < start) {
      response.writeHead(416, { "content-range": `bytes */${source.size}` }).end();
      return;
    }
    headers["content-range"] = `bytes ${start}-${end}/${source.size}`;
  }
  response.writeHead(range ? 206 : 200, { ...headers, "content-length": end - start + 1 });
  if (request.method === "HEAD") {
    response.end();
    return;
  }
  const stream = createReadStream(video, { start, end });
  response.on("close", () => stream.destroy());
  stream.on("error", () => response.destroy());
  stream.pipe(response);
});
server.listen(0, "127.0.0.1", () => {
  console.log(`CanvasTTY HUD fixture http://127.0.0.1:${server.address().port}${route}`);
  console.log("Press Ctrl+C to stop.");
});
