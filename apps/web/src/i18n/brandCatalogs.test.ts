import { BRAND_NAME } from "@t3tools/shared/brand";
import { gtFallback } from "gt-react";
import { describe, expect, it } from "vite-plus/test";

import { SUPPORTED_LOCALES } from "./locales";

type Catalog = Record<string, unknown>;

const catalogs = Object.fromEntries(
  Object.entries(
    import.meta.glob<Catalog>("./translations/*.json", { eager: true, import: "default" }),
  ).map(([file, catalog]) => [file.replace(/^.*\/|\.json$/g, ""), catalog]),
);
const readCatalog = (locale: string): Catalog => {
  const catalog = catalogs[locale];
  if (catalog === undefined) throw new Error(`No catalog for ${locale}`);
  return catalog;
};

const english = readCatalog("en");
const brandKeys = Object.keys(english).filter(
  (key) => typeof english[key] === "string" && (english[key] as string).includes("{brand}"),
);
const translatedLocales = SUPPORTED_LOCALES.filter((locale) => locale !== "en");

describe("brand in the translation catalogs", () => {
  it("has a catalog for every supported language", () => {
    expect(Object.keys(catalogs).toSorted()).toEqual([...SUPPORTED_LOCALES].toSorted());
  });

  it.each(translatedLocales)("%s keeps the {brand} argument wherever English has it", (locale) => {
    const catalog = readCatalog(locale);
    expect(brandKeys.length).toBeGreaterThan(0);
    const missing = brandKeys.filter(
      (key) => typeof catalog[key] === "string" && !(catalog[key] as string).includes("{brand}"),
    );
    expect(missing).toEqual([]);
    expect(JSON.stringify(catalog)).not.toMatch(/T3[ -]Code/);
  });

  it("renders a German brand message with the app's name", () => {
    const german = readCatalog("de");
    const key = brandKeys.find((candidate) => typeof german[candidate] === "string");
    expect(key).toBeDefined();
    const rendered = gtFallback(german[key!] as string, {
      brand: BRAND_NAME,
      organization: "Acme",
      $locale: "de",
    });
    expect(rendered).toContain(BRAND_NAME);
    expect(rendered).not.toContain("{brand}");
    expect(rendered).not.toBe(english[key!]);
  });
});
