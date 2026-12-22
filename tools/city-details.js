// Writes the population and the region of each city of the link dictionary, for
// `crates/btt-planner/data/city_details.tsv`.
//
// The place search ranks cities by population and shows the region next to the name. These
// details are not in `cities.tsv`, because links depend on that file and its lines never change.
// The data comes from the GeoNames files `cities15000.txt` and `admin1CodesASCII.txt`, which are
// licensed under CC BY 4.0. Run `node tools/city-details.js <cities15000.txt>
// <admin1CodesASCII.txt>` from the root of the repository.
//
// Line n of the output belongs to line n of the dictionary. It holds the population and the
// region, separated by a tab. The population is 0 when GeoNames no longer lists the city. The
// region is empty outside the countries below.

import fs from 'node:fs';

const DICTIONARY = 'crates/btt-model/data/cities.tsv';
const OUTPUT = 'crates/btt-planner/data/city_details.tsv';

// The countries where travellers name a city with its state or province.
const COUNTRIES_WITH_REGIONS = new Set(['CA', 'US']);

// The largest difference in degrees between the positions of a city in the dictionary and in
// GeoNames, on either axis. GeoNames moves the point of a city now and then.
const MAXIMUM_OFFSET_DEGREES = 0.2;

const [citiesFile, regionsFile] = process.argv.slice(2);
if (citiesFile === undefined || regionsFile === undefined) {
  console.error('usage: node tools/city-details.js <cities15000.txt> <admin1CodesASCII.txt>');
  process.exit(1);
}

const regionNames = new Map(
  fs
    .readFileSync(regionsFile, 'utf8')
    .split('\n')
    .map((line) => line.split('\t'))
    .map(([code, name]) => [code, name]),
);

const cities = [];
const cityByPosition = new Map();
for (const line of fs.readFileSync(citiesFile, 'utf8').split('\n')) {
  const fields = line.split('\t');
  if (fields.length < 15) {
    continue;
  }
  const country = fields[8];
  const city = {
    names: new Set([fields[1], fields[2], ...fields[3].split(',')]),
    latitude: Number(fields[4]),
    longitude: Number(fields[5]),
    population: Number(fields[14]),
    region: COUNTRIES_WITH_REGIONS.has(country) ? (regionNames.get(`${country}.${fields[10]}`) ?? '') : '',
  };
  cities.push(city);
  cityByPosition.set(`${Math.round(city.latitude * 1e6)}\t${Math.round(city.longitude * 1e6)}`, city);
}

/** Returns the city at a position of the dictionary, or else the biggest city with the name near it. */
function cityOf(name, position) {
  const atPosition = cityByPosition.get(position);
  if (atPosition !== undefined) {
    return atPosition;
  }
  const [latitude, longitude] = position.split('\t').map((text) => Number(text) / 1e6);
  return cities
    .filter(
      (city) =>
        city.names.has(name) &&
        Math.abs(city.latitude - latitude) <= MAXIMUM_OFFSET_DEGREES &&
        Math.abs(city.longitude - longitude) <= MAXIMUM_OFFSET_DEGREES,
    )
    .sort((a, b) => b.population - a.population)[0];
}

let missing = 0;
const lines = fs
  .readFileSync(DICTIONARY, 'utf8')
  .split('\n')
  .filter((line) => line !== '')
  .map((line) => {
    const [name, latitude, longitude] = line.split('\t');
    const city = cityOf(name, `${latitude}\t${longitude}`);
    if (city === undefined) {
      missing += 1;
    }
    return `${city?.population ?? 0}\t${city?.region ?? ''}`;
  });
fs.mkdirSync('crates/btt-planner/data', { recursive: true });
fs.writeFileSync(OUTPUT, `${lines.join('\n')}\n`);
console.log(`${lines.length} lines in ${OUTPUT}, ${missing} without a city in GeoNames`);
