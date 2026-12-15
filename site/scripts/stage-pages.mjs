import { cp, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { docsBase, homepage } from "../pages-target.mjs";

if (!homepage) throw new Error("PAGES_ORIGIN is required to stage the GitHub Pages site.");

const build = fileURLToPath(new URL("../dist/", import.meta.url));
const artifact = fileURLToPath(new URL("../.pages/", import.meta.url));
const files = await readdir(build, { recursive: true });
const landingTemplate = await readFile(new URL("../landing/index.html", import.meta.url), "utf8");

// Fail packaging if a layout drops the header controls or their font.
function checkHeader(html, page) {
  const header = html.match(/<header\b[^>]*>[\s\S]*?<\/header>/)?.[0] ?? "";
  for (const [tag, control] of [["a", "language"], ["button", "theme"]]) {
    const pattern = new RegExp(`<${tag}\\b[^>]*\\bdata-site-${control}\\b`, "g");
    if (header.match(pattern)?.length !== 1) {
      throw new Error(`${page}: expected one ${control} control in the header`);
    }
  }
}

checkHeader(landingTemplate, "homepage");
const icons = await readFile(join(build, "assets", "navigation-icons.woff2"));
if (icons.toString("ascii", 0, 4) !== "wOF2") throw new Error("Invalid header icon font");

await rm(artifact, { recursive: true, force: true });
await cp(build, join(artifact, "docs"), { recursive: true });
await writeFile(join(artifact, "index.html"), landingTemplate.replace("{{homepage}}", homepage));

for (const rootAsset of ["404.html", "robots.txt", "llms.txt", "llms-full.txt", ".well-known"]) {
  if (files.includes(rootAsset)) {
    await cp(join(build, rootAsset), join(artifact, rootAsset), { recursive: true });
  }
}

// GitHub forwards old github.io URLs to the same path on the custom domain.
// Keep existing documentation bookmarks usable after adding the docs prefix.
for (const file of files) {
  if (file.endsWith(".html")) checkHeader(await readFile(join(build, file), "utf8"), file);
  if (!file.endsWith("/index.html")) continue;
  const page = file.slice(0, -"/index.html".length);
  const path = page.split("/").map(encodeURIComponent).join("/");
  const target = `${docsBase}/${path}/`;
  const folder = join(artifact, page);
  await mkdir(folder, { recursive: true });
  await writeFile(join(folder, "index.html"), `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="robots" content="noindex">
  <link rel="canonical" href="${target}">
  <title>Vela documentation</title>
  <script>location.replace(${JSON.stringify(target)} + location.search + location.hash)</script>
  <noscript><meta http-equiv="refresh" content="0; url=${target}"></noscript>
</head>
<body><a href="${target}">Open the Vela documentation</a></body>
</html>
`);
}

console.log(`Staged ${relative(process.cwd(), artifact)} for ${homepage} with docs at ${docsBase}/`);
