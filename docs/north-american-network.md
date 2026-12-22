# Plan for the North American train network

This plan adds the passenger trains in the United States and Canada to BTT. It covers the timetable, place search, planning, maps, tickets, prices, passes and the interface. Each work package names its files, its tests and the result that completes it.

The plan is based on the code at commit `c37a62c` and on a trial build on 2026-12-22. The trial used the unmodified builder and router with eleven North American feeds.

## Main decisions

1. **One bundle for both continents.** The North American feeds go into `data/builder.toml`, and the app keeps one timetable bundle.
2. **Intercity trains first.** The first release has Amtrak, VIA Rail and Brightline. Commuter railways come next, in three groups.
3. **App release before the data.** The app must know US and Canadian countries, shops and passes before the public bundle contains these trains. Otherwise it gives wrong ticket advice.
4. **Correct advice before price estimates.** A ride without a usable price shows "price unknown" and a link to the operator. It does not show a European estimate.

### Reasons for one bundle

| Measure | European bundle | North American trial bundle |
| --- | --- | --- |
| Stations | 31,974 | 1,750 |
| Compressed size | 10.0 MB | 0.37 MB |
| Unpacked size | 71 MB | 3.2 MB |

- The trial adds about 4 percent to the download.
- The bundle stores `longest_trip_days` for each RAPTOR route. A train that runs for four nights therefore does not widen the search on European routes.
- `BUNDLE_FORMAT_VERSION` can stay at 3, because the trial needed no new field.
- The manifest, the updater, the web download and the storage code need no region setting.

A separate bundle for each region is the rejected alternative. It isolates build failures, but it needs changes in `timetable_status.rs`, `timetable_updates.rs`, `ui/web/src/storage.ts`, `tools/assemble-pages-site.js` and the release workflow. Reconsider it if the combined benchmark in work package 1 fails.

The combined build has not been tested. The size above is the sum of two separate builds.

## Trial results

The builder completed in 33 seconds with Amtrak, VIA Rail, Brightline, Long Island Rail Road, Metro-North, MBTA, SEPTA, Metrolink, Caltrain, Metra and GO Transit. It wrote 40,982 trips and 1,860 RAPTOR routes. No station matched a European Trainline station by mistake.

### Working legs

`plan_on_bundle` returned plausible trains for these legs on 2027-01-12. Each search took between 2 and 60 ms.

| Leg | Trains found |
| --- | --- |
| New York to Los Angeles | Lake Shore Limited 49, Southwest Chief 3 |
| Boston to Miami | Acela, Silver Meteor, Brightline |
| San Francisco to Los Angeles | Caltrain 116, Coast Starlight 11 |
| Chicago to San Antonio | Texas Eagle 421 |
| Chicago to Portland | Empire Builder 27, without a change |
| Toronto to New York | Maple Leaf |
| Toronto to Montréal | VIA Rail |

Toronto to Vancouver also offers the direct VIA Rail train 1 on 2027-01-17, a journey of four nights. It is only the second result. The first result goes through Chicago and includes a wait of more than seven hours at the border between Sarnia and Port Huron.

### Defects found

| Defect | Example | Work package |
| --- | --- | --- |
| A station gets the time zone of the agency | Los Angeles and Chicago Union Station get `America/New_York` | 1 |
| A large station is split into several stations | Los Angeles and "L.A. Union Station", three stations in New Haven | 1 |
| One train has two numbers | The Maple Leaf is 64 at Amtrak and "97-64" at VIA Rail | 1 |
| A train label lacks its category | Caltrain has no `route_long_name` | 1, 7 |
| Two cities have the same name | Vancouver in Washington and in British Columbia | 2 |

Code reading showed two more defects. `shop_link` in `crates/btt-ticketing/src/links.rs` returns Trainline for an unknown country. `pass_accepted` in `crates/btt-fares/src/reservations.rs` checks only category and operator, so an Interrail pass would cover an Amtrak train.

## Work order

| Release | Work packages | Result for the traveller |
| --- | --- | --- |
| A | 1, 2, 4 | The app is ready, but the public bundle is unchanged |
| B | 3, 8, then the three intercity feeds | Plans on Amtrak, VIA Rail and Brightline with maps and correct shops |
| C | 5, 7 | Price estimates and commuter trains |
| D | 6 | Rail passes in the United States and Canada |

Work package 0 comes before all others. Packages 2, 3 and 4 are independent of each other. In package 7, each feed can be a separate pull request.

## Work package 0: Licences and scope

1. Check the terms of each feed before its trains go into a public bundle.
2. Record the result as `license` and `license_url` in `data/builder.toml`.
3. Ask Amtrak and Brightline for permission if their terms remain unclear.

| Feed | Known state |
| --- | --- |
| VIA Rail | Open Government Licence - Canada |
| GO Transit, UP Express | Open Government Licence - Ontario, attribution required |
| exo | CC-BY |
| MBTA | MassDOT developer licence, attribution required |
| Metra, MTA, Sound Transit, Caltrain | Own terms, not yet reviewed |
| Amtrak, Brightline | No licence found |

The builder uses `license` from `data/builder.toml` only when the Transitous configuration lists none. The attribution list in `AboutDialog.svelte` must show each new source.

**Done when** each feed in release B has a recorded licence decision.

## Work package 1: Timetable builder

### Feeds

Add these feeds to `data/builder.toml`. All three mirror names downloaded and built in the trial.

| `mirror_name` | Rail trips in the feed | Label |
| --- | --- | --- |
| `us_Amtrak` | 1,702 | `route_long_name` as category, `trip_short_name` as number |
| `ca_Viarail` | 83 | "VIA Rail" as category, `trip_short_name` as number |
| `us_Brightline` | 302 | "Brightline" as category, `trip_short_name` as number |

The names are case-sensitive. For example, `us_brightline` returns 404. The filter on `route_type` already excludes the Amtrak and VIA Rail buses.

### Time zones

Every Amtrak and VIA Rail stop has a `stop_timezone`, but `load.rs` does not read that column. `sql/03b_bundle_stations.sql` then uses the default zone of the feed.

1. Load `stop_timezone` into `feed_stops` and `feed_stations`.
2. Select the zone of a station in this order: Trainline, `stop_timezone`, `TimeZoneFinder` from `btt-geo`, default zone of the feed.
3. Keep the agency zone for the conversion of stop times to UTC. GTFS defines the times in that zone, and `resolve.rs` already does this.
4. Report each station whose `stop_timezone` differs from the zone found by its coordinates.

`TimeZoneFinder` covers the whole world. Compare the zones of European stations before and after this change, because some of them also use the feed default today.

### Station groups

The builder groups feed stations within 100 m, or with the same station key or Trainline station. Large North American stations fail all three tests.

1. Add `data/station_links.toml` with explicit pairs of feed stations and an optional display name.
2. Apply the links in `sql/03_match_stations.sql` as a new `link_kind` in `station_group_links`.
3. Fail the build when a link names a feed station that does not exist, unless its feed was skipped.
4. Start with Los Angeles Union Station, New Haven and Philadelphia 30th Street. Boston South Station, New York Penn Station and Chicago Union Station were already grouped in the trial.
5. Review all pairs of stations from different feeds within 600 m, and add the correct ones.

Do not group separate buildings that need a real walk, such as Chicago Union Station and Ogilvie. A footpath connects them. Long Island Rail Road and Metro-North platforms at Grand Central also need a check of the walking time.

Remove suffixes such as "Amtrak Station" from display names. The current name selection is `min(name)`, which prefers names by alphabet and not by quality.

### Trains in two feeds

`merge_duplicate_trips` compares train numbers. The Maple Leaf has the numbers 64 and "97-64", so the two copies cannot match. The label pattern for `ca_Viarail` must extract the number after the hyphen, because the Amtrak trains 63 and 64 are "98-63" and "97-64" at VIA Rail. Add a test for this train, because its number and its intermediate times differ between the feeds. Also check Amtrak Cascades and the Adirondack against VIA Rail.

The Amtrak feed contains the stop "Canadian Border", which became a station in the trial bundle. Exclude it, after a check that passengers cannot board there.

### Footpaths across the border

The builder creates a footpath between Sarnia and Port Huron from the distance alone. The planner therefore offers a border walk that takes no account of the river between the stations. Add a list of forbidden footpaths to `data/station_links.toml`, and put this pair in it.

### Night trains

`offers_berths` is true for route type 105 or for a category in the global `night_train_categories`. Amtrak and VIA Rail use neither.

1. Move `night_train_categories` to an optional list per feed, in addition to the global list.
2. List the trains with sleeping cars by route name for Amtrak and by train number for VIA Rail.
3. Take these lists from the operator pages, and record the page and the date.

Do not derive berths from the length of a trip. Some overnight trains have only seats.

### Failure of one feed

`download_feeds` stops the build at the first failed download. A North American server could then block the weekly European update.

Add a domain enum `FeedRequirement { Required, Optional }` to the feed configuration, with `Required` as the default. When an `Optional` feed fails, the builder logs a warning, omits the feed and lists it in the build report. Use `Optional` for all North American feeds. The published bundle then lacks those trains until the next build.

### Tests

- Extend `crates/btt-builder/tests/pipeline.rs` with a feed that has two time zones, one linked station pair, one skipped feed and the two Maple Leaf numbers.
- Build the combined bundle and run `benchmark_legs check`.
- Measure memory and time in `.github/workflows/timetable.yml`. The job has a limit of 60 minutes and the DuckDB limit is 8 GB.

**Done when** all of these are true:

- Los Angeles, Denver, Chicago, Phoenix, Winnipeg and Vancouver have their own zones.
- The European benchmark legs do not change, and the search time stays within the normal variation.
- The legs in the trial table return the same trains on the combined bundle.
- The Maple Leaf occurs once on each day.

## Work package 2: Countries and place search

### Countries

`btt-geo` maps time zones to English country names, and `btt-fares` maps time zones to ISO codes. Both tables contain only Europe.

1. Create one table in `btt-geo` with time zone, ISO code and English name.
2. Remove `crates/btt-fares/src/country.rs`, and use the shared table in `btt-ticketing`.
3. Add every zone in the IANA file `zone.tab` for `US`, `CA` and `MX`.
4. Test that every zone in the bundle has a country.

Mexico is in the table because places there can occur in searches near the border. This plan has no Mexican timetable.

### Cities

`tools/city-dictionary.js` reads GeoNames for a fixed list of European countries. Place search uses the line number in `cities.tsv` as the rank of a city. Links also use these line numbers, so the file is append-only. New York would therefore rank below every European town in the file.

1. Add `US` and `CA` to `COUNTRIES`, and append the cities.
2. Store the population rank in a separate generated file, so that link indices do not change.
3. Use that rank in `PlaceImportance::City` and `context_city_of`.
4. Store the state or province for US and Canadian cities.
5. Show it in results, for example "Vancouver, British Columbia" and "Vancouver, Washington".

Compare European search results before and after the change. The rank by population must not reorder them without a reason.

### Links

`stations.tsv`, `cities.tsv`, `trains.tsv` and the lists in `vocabulary.rs` are append-only. Append the new stations, trains, categories, operators and time zones, and generate `vocabularies.ts` again. Deploy the viewer before an app can create links with the new entries. An older viewer cannot decode them.

**Done when** "Portland", "Springfield" and "Vancouver" show distinct results, and all existing link fixtures still decode.

## Work package 3: Maps and distances

1. Change `BOX` in `tools/offline-basemap.js` to a list of regions, and add longitude -170 to -50 and latitude 14 to 72.
2. Select the largest cities per region, because one shared `CITY_COUNT` would remove European labels.
3. Measure the size of `basemap.geojson`, now 1.1 MB. Load the North American part on demand if the file doubles.
4. Generate `rail-graph.bin` again from the combined bundle.
5. Load the shapes from `shapes.txt` for feeds where the straight line between stops is misleading.

`ride_path.rs` limits an edge of a regional train to 25 km. Many North American trains stop less often, so check which categories fall under `REGIONAL_CATEGORIES`. The distance also affects the price model. Amtrak, VIA Rail and Brightline publish shapes, so compare the calculated distance with the shape length for ten long routes.

**Done when** the map shows the full route from New York to Los Angeles offline. Each of the ten distances must differ by less than 10 percent from its shape.

## Work package 4: Ticket advice

1. Add Amtrak, VIA Rail, Brightline and the commuter operators to `data/operators.toml`.
2. Change `shop_link` to use the operator first and the country second.
3. Return an enum `ShopLink { Operator(..), Country(..), Unknown }` instead of a Trainline default for an unknown country.
4. Limit Interrail coverage to a list of member countries, in the `[coverage]` table of `interrail_rules.toml`. Require that both ends of the ride are in the list.
5. Return no reservation rule for berths outside those countries. `for_ride` now applies the European night rule to every train with berths.
6. Add booking windows for each operator to `data/fares/booking_windows.toml`, with source and date.
7. Hide vagonWEB links for these operators. No rule in `data/vagonweb.toml` matches them today.

VIA Rail publishes a deep link in `ticketing_deep_links.txt`, `https://reservia.viarail.ca/google-results`. Check its parameters before use. For Amtrak and Brightline, link to the start page unless a documented deep link exists.

A missed connection on separate tickets has larger consequences here, because many long-distance trains run once a day or less. Prefer one Amtrak ticket for consecutive Amtrak trains, and warn when a change between operators is shorter than two hours.

**Done when** a trip with an Interrail pass and an Amtrak ride charges the Amtrak ride separately. No ride in the United States or Canada may link to Trainline.

## Work package 5: Prices and currencies

### Currencies

`ExchangeRates` contains five European currencies. Add USD and CAD from the ECB rates in `btt-quotes/src/ecb.rs`. `Price` already stores the original amount, so the calculation can stay in euro cents.

The interface always shows "€" from `ui/shared/src/tickets.ts`. Add a display currency setting to the preferences. The default is EUR. Convert only for display, so that stored trips and the price model do not change.

### Estimates

1. Add `US` and `CA` priors to `data/fares/price_model.toml`, with operators and train kinds.
2. Collect at least 100 fares for Amtrak, 50 for VIA Rail and 30 for Brightline, with different distances and days before departure.
3. Use published zone tables for commuter railways. Many of them have fixed fares, which are more exact than a model.
4. Price a sleeper separately. An Amtrak sleeper is sold as a private room, so the price for each berth in the European model does not fit. Record how each operator combines the room and the seat fare.
5. Run `price_experiments`, and compare the error inside and outside Europe.

Keep "price unknown" for an operator until its estimates meet the coverage target in `docs/price-model.md`. That target is 80 percent of fares inside the range.

### Live prices

Add live quotes only for an operator whose terms permit automated requests. This plan includes no scraper. The booking page reader in `booking_page.rs` accepts only 24-hour times and four currency forms. It needs 12-hour times, `$`, `US$` and `CA$` before it can read these shops.

**Done when** all three intercity operators either have estimates that meet the target or show "price unknown".

## Work package 6: Rail passes

The USA Rail Pass costs $499 and is valid for 10 coach segments in 30 days. A segment is one boarding of a train. Interrail counts travel days instead, so the current types do not describe this pass.

1. Generalise the pass into an enum in `btt-model`, for example `PassAllowance { TravelDays(..), Segments(..) }`.
2. Rename `InterrailPassPolicy`, `OwnedInterrailPass` and `TicketProduct::InterrailPass` to `RailPass` names, with a pass product as a field.
3. Move the rules for each product to data files, including area, class, validity and reservations.
4. Increase `CURRENT_TRIP_SCHEMA_VERSION` to 6, and add a migration and a `trip_v5.json` fixture.
5. Extend `pass_plan.rs` and `cost_search.rs`. The search now has a limit of three pass travel days and does not count segments.
6. Keep the old pass encoding readable in shared links.

Check two rules with Amtrak before the implementation. A connecting bus can use a segment, and seats for pass holders can sell out. The price and rules of the Canrailpass have not been verified.

**Done when** Boston to Seattle with an owned USA Rail Pass uses the correct number of segments, and all Interrail tests still pass.

## Work package 7: Commuter railways

Add the feeds in three groups. Each feed needs a label rule, a licence decision and a check of its station links.

| Group | Railway | Label or feed issue |
| --- | --- | --- |
| 1 | Long Island Rail Road, Metro-North, MBTA, SEPTA, Metrolink, Metra | Built in the trial. SEPTA needs the mirror, because its own ZIP file contains other ZIP files |
| 1 | Caltrain | Use `route_short_name` as category |
| 1 | GO Transit | The number is only in `trip_id`, and the feed ends on 2027-01-01 |
| 2 | NJ Transit, UTA FrontRunner, DART and TRE, UP Express | No train numbers. Use the line name |
| 2 | South Shore Line | No train numbers. Two time zones |
| 2 | MARC, SMART | The number has a prefix, such as "Train 400" or "Trip 5" |
| 2 | VRE, Coaster, Sounder | Numbers are correct |
| 2 | RTD in Denver, West Coast Express | Label not yet checked |
| 3 | SunRail, Tri-Rail, Rail Runner, Alaska Railroad, Ontario Northland, exo | Address known, feed not yet downloaded |

No separate feed was found for Shore Line East. The feed for CTtransit contains only buses.

A feed can end before the 90-day window. Add its last service day to the build report. The planner must not present a date after that day as a day without trains.

Metro-North and UP Express have more than 20,000 trips each in their feeds, mostly as copies for different days. Record the change in bundle size and search time for each group.

**Done when** each feed has a label check with `agency_survey`, one tested leg and a recorded licence.

## Work package 8: Interface and documents

1. Add settings for miles and for a 12-hour clock in `ui/shared/src/format.ts`. Keep kilometres and the 24-hour clock as defaults.
2. Show the time zone at both ends of a ride when the zones differ. A trip from New York to Los Angeles crosses three hours.
3. Show the number of nights for a train that runs longer than one night.
4. Replace "Europe" in `README.md`, `AboutDialog.svelte`, `TimetableDialog.svelte`, `LandingPage.svelte` and `ui/viewer/index.html`.
5. Update `docs/journey-planning.md`, `docs/rail-geometry.md` and `docs/night-train-fares.md` where they state a European limit.
6. Add example trips in North America to the landing page.

Also check the default time windows. A departure window of 07:00 to 20:00 and a limit on arrival can exclude the only daily train. For Seattle to San Diego, the trial found a detour through Spokane. Show the direct train that falls outside the window as an alternative, with the reason.

**Done when** a long trip is readable on a phone, including a train with four nights.

## Limits of the first release

- Amtrak Thruway buses are not included, so places that only these buses serve have no connection.
- `transfers.txt` is not read, so guaranteed connections have the normal change time.
- Border checks have no extra time.
- Delays are not included. Amtrak and VIA Rail share tracks with freight trains, so a short change is a larger risk than the timetable shows.
- Mexico is not included. No feed for Tren Maya was found.
## Risks

| Risk | Effect | Measure |
| --- | --- | --- |
| Amtrak does not permit redistribution | The main network is missing | Decide in work package 0, before any other work |
| An older app reads the new bundle | Trainline links and Interrail coverage for US trains | Raise `MINIMUM_APP_VERSION` with release B. Older apps then need an update to receive new timetables |
| The combined search is slower | Slower plans in Europe | Benchmark gate in work package 1, separate bundles as the alternative |
| A feed changes its labels or station keys | Wrong names or failed links | Label checks in the build report, `Optional` feeds |
| Few price observations | Poor estimates | "Price unknown" until the target is met |

## Open questions

1. Is a public bundle with Amtrak data acceptable if Amtrak publishes no licence? Recommended: ask Amtrak first, and use the data only in local builds until then.
2. Which commuter railways are in scope? Recommended: group 1 with release C, and the others by demand.
3. Is a display currency setting wanted, or are euro amounts with the original amount enough? Recommended: add the setting in release C.
4. Is pass support worth a new trip schema version? Recommended: yes, but as the last release.
5. Can old app versions stop receiving timetables after release B? Recommended: yes, one month after release A.

## Sources

- [Amtrak GTFS](https://content.amtrak.com/content/gtfs/GTFS.zip) and the [discussion about its licence](https://community.openstreetmap.org/t/gtfs-data-for-amtrak-us/98342)
- [VIA Rail developer resources](https://viarail.ca/en/developer-resources)
- [Brightline GTFS](https://feed.gobrightline.com/bl_gtfs.zip)
- [Transitous](https://transitous.org) for the mirrored feeds
- [USA Rail Pass](https://www.amtrak.com/rail-passes.html)
