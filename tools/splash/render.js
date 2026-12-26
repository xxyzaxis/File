// Draws the splash scene frame by frame: node render.js <folder for the frames> <count>   (needs playwright)
const { chromium } = require("playwright");
const fs = require("fs");
const path = require("path");

const [folder, count] = [process.argv[2], Number(process.argv[3])];
const assets = path.join(__dirname, "..", "..", "crates", "fw-app", "assets");
const read = (name) => fs.readFileSync(path.join(assets, name), "utf8");

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 520, height: 300 }, deviceScaleFactor: 2 });
  await page.goto("file://" + path.join(__dirname, "scene.html"));
  await page.evaluate(([logo, wordmark]) => {
    document.getElementById("logo").innerHTML = logo;
    const holder = document.getElementById("name");
    holder.innerHTML = wordmark;
    const svg = holder.querySelector("svg");
    svg.querySelector("svg").remove();
    const [, , width] = svg.getAttribute("viewBox").split(" ").map(Number);
    svg.setAttribute("viewBox", `1120 320 ${width - 1120} 560`);
    svg.style.width = "210px";
  }, [read("foldwick.svg"), read("foldwick-wordmark.svg")]);
  for (let i = 0; i < count; i++) {
    await page.evaluate((t) => window.draw(t), i / count);
    await page.screenshot({ path: path.join(folder, `f${String(i).padStart(3, "0")}.png`) });
  }
  await browser.close();
})();
