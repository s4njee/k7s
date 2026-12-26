// Run the web app's TS modules under plain node, which strips types natively:
// resolve their extensionless imports ("../types") as Vite does, and give them
// Vite's `import.meta.env` (VITE_* from the real environment, e.g. VITE_STRESS).
import { registerHooks } from "node:module";

globalThis.__viteEnv = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.startsWith("VITE_")));

registerHooks({
  load(url, context, next) {
    const result = next(url, context);
    if (url.endsWith(".ts") && result.source) {
      const source = String(result.source).replaceAll("import.meta.env", "globalThis.__viteEnv");
      return { ...result, source };
    }
    return result;
  },
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (err) {
      if (specifier.startsWith(".") && !/\.[cm]?[jt]s$/.test(specifier)) {
        for (const ext of [".ts", "/index.ts"]) {
          try {
            return next(specifier + ext, context);
          } catch {}
        }
      }
      throw err;
    }
  },
});
