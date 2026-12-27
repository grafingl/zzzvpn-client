// Собирает таблицы часовых поясов и названий стран из данных Unicode CLDR.
// Запуск: npm install --no-save cldr-core cldr-bcp47 && node tools/gen-tables.mjs
import { readFileSync, writeFileSync } from "node:fs";

const load = (path) => JSON.parse(readFileSync(path, "utf8"));
const zones = load("node_modules/cldr-core/supplemental/windowsZones.json").supplemental;
const aliases = load("node_modules/cldr-bcp47/bcp47/timezone.json");

const windowsByIana = new Map();
for (const { mapZone } of zones.windowsZones.mapTimezones) {
  for (const iana of mapZone._type.split(" ").filter(Boolean)) {
    const known = windowsByIana.get(iana);
    if (known && known !== mapZone._other) throw new Error(`${iana}: ${known} / ${mapZone._other}`);
    windowsByIana.set(iana, mapZone._other);
  }
}
for (const zone of Object.values(aliases.keyword.u.tz)) {
  if (!zone._alias) continue;
  const names = [...zone._alias.split(" ").filter(Boolean), ...(zone._iana ? [zone._iana] : [])];
  const windows = names.map((name) => windowsByIana.get(name)).find(Boolean);
  if (windows) for (const name of names) windowsByIana.set(name, windows);
}

const table = (rows) => rows.sort().join("\n") + "\n";
writeFileSync(
  "crates/core/data/timezones.tsv",
  `# CLDR ${zones.version._cldrVersion}: пояс IANA → пояс Windows\n` + table([...windowsByIana].map((row) => row.join("\t"))),
);

const territories = load("node_modules/cldr-core/supplemental/territoryInfo.json").supplemental.territoryInfo;
const russian = new Intl.DisplayNames(["ru"], { type: "region", style: "short" });
writeFileSync(
  "crates/core/data/countries.tsv",
  "# Код страны → название\n" +
    table(Object.keys(territories).filter((code) => code !== "ZZ").map((code) => `${code}\t${russian.of(code)}`)),
);
