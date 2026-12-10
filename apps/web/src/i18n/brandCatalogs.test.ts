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

/** A GT message names a variable as `["name"]`, or `["name", "plural", forms]`. */
const hasBrandVariable = (message: unknown): boolean =>
  Array.isArray(message) &&
  (message[0] === "brand" ||
    message.some(
      (part) =>
        hasBrandVariable(part) ||
        (typeof part === "object" &&
          part !== null &&
          !Array.isArray(part) &&
          Object.values(part).some(hasBrandVariable)),
    ));

// Upstream's product name, short or long, as its own messages spell it.
const UPSTREAM_NAME = /T3[ -]Code|T3 (?:[Ss]erver|home|team|threads?)\b/;

const english = readCatalog("en");
const brandKeys = Object.keys(english).filter((key) => hasBrandVariable(english[key]));
const translatedLocales = SUPPORTED_LOCALES.filter((locale) => locale !== "en");

describe("brand in the translation catalogs", () => {
  it("has a catalog for every supported language", () => {
    expect(Object.keys(catalogs).toSorted()).toEqual([...SUPPORTED_LOCALES].toSorted());
  });

  it("names the app only through the brand variable in English", () => {
    expect(brandKeys.length).toBeGreaterThan(0);
    const named = Object.entries(english)
      .filter(([, message]) => UPSTREAM_NAME.test(JSON.stringify(message)))
      .map(([key]) => key);
    expect(named).toEqual([]);
  });

  it.each(translatedLocales)("%s keeps the brand variable wherever English has it", (locale) => {
    const catalog = readCatalog(locale);
    const missing = brandKeys.filter(
      (key) => catalog[key] !== undefined && !hasBrandVariable(catalog[key]),
    );
    expect(missing).toEqual([]);
    expect(JSON.stringify(catalog)).not.toMatch(UPSTREAM_NAME);
  });
});
