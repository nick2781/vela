const origin = process.env.PAGES_ORIGIN;
const pagesBase = (process.env.PAGES_BASE_PATH ?? "").replace(/\/$/, "");

export const docsSite = origin || "https://nick2781.github.io/vela";
export const docsBase = origin ? `${pagesBase}/docs` : "/vela";
export const homepage = origin ? new URL(`${pagesBase}/`, origin).href : undefined;
