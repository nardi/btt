-- Step 3: collapses platforms into stations, matches each station to the Trainline stations
-- dataset and links stations that describe the same station. Expects the table trainline_raw
-- and the variables stopword_pattern, match_radius_meters, code_match_radius_meters,
-- same_name_radius_meters, accepted_similarity, uncertain_similarity and station_merge_radius_meters.

-- Rewrites Cyrillic and Greek letters in a lowercase name as the Latin letters a transliteration
-- would use, so "софия" and "sofia" compare on similar strings. Other scripts pass unchanged.
CREATE MACRO latin_letters(name) AS replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(name, 'щ', 'sht'), 'ж', 'zh'), 'ч', 'ch'), 'ш', 'sh'), 'ю', 'yu'), 'я', 'ya'), 'ц', 'ts'), 'ъ', 'a'), 'ь', ''), 'ј', 'j'), 'љ', 'lj'), 'њ', 'nj'), 'ђ', 'dj'), 'ћ', 'c'), 'џ', 'dz'), 'ѓ', 'gj'), 'ќ', 'kj'), 'ѕ', 'dz'), 'а', 'a'), 'б', 'b'), 'в', 'v'), 'г', 'g'), 'д', 'd'), 'е', 'e'), 'з', 'z'), 'и', 'i'), 'й', 'y'), 'к', 'k'), 'л', 'l'), 'м', 'm'), 'н', 'n'), 'о', 'o'), 'п', 'p'), 'р', 'r'), 'с', 's'), 'т', 't'), 'у', 'u'), 'ф', 'f'), 'х', 'h'), 'ы', 'y'), 'э', 'e'), 'θ', 'th'), 'χ', 'ch'), 'ψ', 'ps'), 'ξ', 'x'), 'α', 'a'), 'ά', 'a'), 'β', 'v'), 'γ', 'g'), 'δ', 'd'), 'ε', 'e'), 'έ', 'e'), 'ζ', 'z'), 'η', 'i'), 'ή', 'i'), 'ι', 'i'), 'ί', 'i'), 'ϊ', 'i'), 'ΐ', 'i'), 'κ', 'k'), 'λ', 'l'), 'μ', 'm'), 'ν', 'n'), 'ο', 'o'), 'ό', 'o'), 'π', 'p'), 'ρ', 'r'), 'σ', 's'), 'ς', 's'), 'τ', 't'), 'υ', 'y'), 'ύ', 'y'), 'ϋ', 'y'), 'ΰ', 'y'), 'φ', 'f'), 'ω', 'o'), 'ώ', 'o'), 'ı', 'i');
-- Lowercases, removes diacritics and punctuation, and strips words such as "hbf", so
-- "Köln Hbf" and "Koeln Hauptbahnhof" compare on "koln" and "koeln".
CREATE MACRO normalized_station_name(name) AS
    trim(regexp_replace(
        regexp_replace(
            regexp_replace(strip_accents(latin_letters(lower(name))), '[^a-z0-9]+', ' ', 'g'),
            getvariable('stopword_pattern'), ' ', 'g'),
        ' +', ' ', 'g'));

-- Rewrites a German local transit name into the order Trainline uses. It drops a leading mode
-- such as "S" or "S+U" and moves a city in parentheses to the front, so
-- "S Ostbahnhof (Berlin)" becomes "Berlin Ostbahnhof".
CREATE MACRO city_first_station_name(name) AS
    regexp_replace(
        regexp_replace(name, '^(S\+U|S|U)\s+', ''),
        '^(.*?)\s*\(([^)]*)\)\s*$', '\2 \1');

-- Every usable Trainline row. City rows group several stations, and rows with same_as duplicate
-- another row. Rows for parts of a station, such as "München Hbf Gleis 5-10", point to the
-- whole station through parent_station_id, and a match on them counts for that station.
CREATE TABLE trainline_stations AS
WITH usable_rows AS (
    SELECT *
    FROM trainline_raw
    WHERE is_city = 'f'
      AND coalesce(same_as, '') = ''
      AND TRY_CAST(latitude AS DOUBLE) IS NOT NULL
      AND TRY_CAST(longitude AS DOUBLE) IS NOT NULL
)
SELECT CAST(coalesce(parents.id, rows.id) AS INTEGER) AS trainline_station_id,
       rows.name,
       CAST(rows.latitude AS DOUBLE) AS latitude,
       CAST(rows.longitude AS DOUBLE) AS longitude,
       nullif(rows.uic, '') AS uic,
       nullif(rows.db_id, '') AS db_id,
       nullif(rows.uic8_sncf, '') AS uic8_sncf,
       nullif(rows.entur_id, '') AS entur_id,
       nullif(coalesce(parents.time_zone, rows.time_zone), '') AS time_zone,
       normalized_station_name(rows.name) AS normalized_name
FROM usable_rows AS rows
LEFT JOIN usable_rows AS parents
  ON parents.id = nullif(rows.parent_station_id, '')
  -- Trainline also files separate stations under a main station, such as Genève Aéroport
  -- under Genève, 5 km away. Only a row close to its parent is a part of it.
 AND haversine_meters(CAST(rows.latitude AS DOUBLE), CAST(rows.longitude AS DOUBLE),
                      CAST(parents.latitude AS DOUBLE), CAST(parents.longitude AS DOUBLE))
     <= getvariable('station_part_radius_meters');

-- The name and position of each station a match can point to, which is never a station part.
CREATE TABLE trainline_whole_stations AS
SELECT CAST(id AS INTEGER) AS trainline_station_id,
       name,
       CAST(latitude AS DOUBLE) AS latitude,
       CAST(longitude AS DOUBLE) AS longitude,
       nullif(time_zone, '') AS time_zone
FROM trainline_raw
WHERE is_city = 'f'
  AND coalesce(same_as, '') = ''
  AND TRY_CAST(latitude AS DOUBLE) IS NOT NULL
  AND TRY_CAST(longitude AS DOUBLE) IS NOT NULL;

-- One row per station key that rail trips use. The row whose stop ID is the key, which is the
-- parent station, names and places the station. Without such a row the platforms do.
CREATE TABLE feed_stations AS
WITH used_station_keys AS (
    SELECT DISTINCT stops.feed_id, stops.station_key
    FROM feed_stop_times AS stop_times
    JOIN feed_stops AS stops USING (feed_id, stop_id)
    ANTI JOIN configured_excluded_stations USING (feed_id, station_key)
)
SELECT stops.feed_id,
       stops.station_key,
       coalesce(any_value(stops.stop_name) FILTER (WHERE stops.stop_id = stops.station_key),
                min(stops.stop_name)) AS name,
       coalesce(any_value(stops.latitude) FILTER (WHERE stops.stop_id = stops.station_key),
                avg(stops.latitude)) AS latitude,
       coalesce(any_value(stops.longitude) FILTER (WHERE stops.stop_id = stops.station_key),
                avg(stops.longitude)) AS longitude,
       max(stops.station_code) AS station_code,
       coalesce(any_value(stops.time_zone) FILTER (WHERE stops.stop_id = stops.station_key),
                min(stops.time_zone)) AS time_zone
FROM feed_stops AS stops
JOIN used_station_keys USING (feed_id, station_key)
WHERE stops.latitude IS NOT NULL AND stops.longitude IS NOT NULL
GROUP BY stops.feed_id, stops.station_key;

-- First pass: official station codes. A separate equality join per scheme keeps DuckDB on hash
-- joins. The Trainline uic column holds other stations' codes for about half of the German
-- rows, so a German UIC code (which starts with 80) is matched on the db_id column instead, where
-- the EVA number is the same as the UIC code. A code match must also lie within
-- code_match_radius_meters, which stops a wrong code from joining two far apart stations.
CREATE TABLE code_matches AS
WITH coded_stations AS (
    SELECT stations.feed_id, stations.station_key, stations.station_code,
           stations.latitude, stations.longitude, feed_config.station_code_scheme
    FROM feed_stations AS stations
    JOIN feed_config USING (feed_id)
    WHERE stations.station_code IS NOT NULL AND feed_config.station_code_scheme <> 'none'
),
code_candidates AS (
    SELECT coded.feed_id, coded.station_key, coded.latitude, coded.longitude,
           trainline.trainline_station_id,
           trainline.latitude AS trainline_latitude, trainline.longitude AS trainline_longitude
    FROM coded_stations AS coded
    JOIN trainline_stations AS trainline ON trainline.uic = coded.station_code
    WHERE coded.station_code_scheme = 'uic' AND NOT starts_with(coded.station_code, '80')
    UNION ALL
    SELECT coded.feed_id, coded.station_key, coded.latitude, coded.longitude,
           trainline.trainline_station_id, trainline.latitude, trainline.longitude
    FROM coded_stations AS coded
    JOIN trainline_stations AS trainline ON trainline.db_id = coded.station_code
    WHERE coded.station_code_scheme = 'eva'
       OR (coded.station_code_scheme = 'uic' AND starts_with(coded.station_code, '80'))
    UNION ALL
    SELECT coded.feed_id, coded.station_key, coded.latitude, coded.longitude,
           trainline.trainline_station_id, trainline.latitude, trainline.longitude
    FROM coded_stations AS coded
    JOIN trainline_stations AS trainline ON trainline.uic8_sncf = coded.station_code
    WHERE coded.station_code_scheme = 'uic8'
    UNION ALL
    SELECT coded.feed_id, coded.station_key, coded.latitude, coded.longitude,
           trainline.trainline_station_id, trainline.latitude, trainline.longitude
    FROM coded_stations AS coded
    JOIN trainline_stations AS trainline ON trainline.entur_id = coded.station_code
    WHERE coded.station_code_scheme = 'entur'
)
SELECT feed_id, station_key, trainline_station_id
FROM code_candidates
WHERE haversine_meters(latitude, longitude, trainline_latitude, trainline_longitude)
      <= getvariable('code_match_radius_meters')
QUALIFY row_number() OVER (PARTITION BY feed_id, station_key ORDER BY trainline_station_id) = 1;

-- Second pass: distance and name, for the stations the first pass left. The margins turn the
-- larger of the two radii into degrees for a bounding box, which lets DuckDB run a range join.
CREATE TABLE unmatched_feed_stations AS
SELECT stations.*,
       normalized_station_name(stations.name) AS normalized_name,
       normalized_station_name(city_first_station_name(stations.name)) AS city_first_name,
       getvariable('same_name_radius_meters') / 111320.0 AS latitude_margin,
       getvariable('same_name_radius_meters') / 111320.0
           / greatest(cos(radians(stations.latitude)), 0.05) AS longitude_margin
FROM feed_stations AS stations
ANTI JOIN code_matches USING (feed_id, station_key);

CREATE TABLE name_distance_candidates AS
SELECT unmatched.feed_id,
       unmatched.station_key,
       unmatched.name AS feed_name,
       trainline.trainline_station_id,
       trainline.name AS trainline_name,
       haversine_meters(unmatched.latitude, unmatched.longitude,
                        trainline.latitude, trainline.longitude) AS distance_meters,
       greatest(
           jaro_winkler_similarity(unmatched.normalized_name, trainline.normalized_name),
           jaro_winkler_similarity(unmatched.city_first_name, trainline.normalized_name)
       ) AS name_similarity,
       -- One name is the other plus a qualifier, as in "Lübben" and "Lübben (Spreewald)".
       -- Jaro-Winkler scores these low when the qualifier is long.
       trainline.normalized_name <> '' AND list_bool_or(list_transform(
           [unmatched.normalized_name, unmatched.city_first_name],
           feed_name -> feed_name <> '' AND (
               starts_with(trainline.normalized_name || ' ', feed_name || ' ')
               OR starts_with(feed_name || ' ', trainline.normalized_name || ' ')))
       ) AS name_is_word_prefix,
       trainline.normalized_name <> ''
           AND trainline.normalized_name IN (unmatched.normalized_name, unmatched.city_first_name)
           AS name_is_equal
FROM unmatched_feed_stations AS unmatched
JOIN trainline_stations AS trainline
  ON trainline.latitude BETWEEN unmatched.latitude - unmatched.latitude_margin
                            AND unmatched.latitude + unmatched.latitude_margin
 AND trainline.longitude BETWEEN unmatched.longitude - unmatched.longitude_margin
                             AND unmatched.longitude + unmatched.longitude_margin
WHERE haversine_meters(unmatched.latitude, unmatched.longitude,
                       trainline.latitude, trainline.longitude)
      <= getvariable('same_name_radius_meters');

-- A similar name counts within the match radius. The same name counts further out, because
-- some Trainline stations sit a few hundred meters off, such as Leiden Centraal.
CREATE TABLE name_distance_matches AS
SELECT *
FROM name_distance_candidates
WHERE (distance_meters <= getvariable('match_radius_meters')
       AND (name_similarity >= getvariable('accepted_similarity') OR name_is_word_prefix))
   OR name_is_equal
QUALIFY row_number() OVER (PARTITION BY feed_id, station_key ORDER BY distance_meters) = 1;

-- Candidates between the two thresholds go into the report and stay unmatched.
CREATE TABLE uncertain_station_matches AS
SELECT candidates.*
FROM name_distance_candidates AS candidates
ANTI JOIN name_distance_matches USING (feed_id, station_key)
WHERE candidates.distance_meters <= getvariable('match_radius_meters')
  AND candidates.name_similarity >= getvariable('uncertain_similarity')
QUALIFY row_number() OVER (
    PARTITION BY candidates.feed_id, candidates.station_key
    ORDER BY candidates.name_similarity DESC) = 1;

CREATE TABLE station_matches AS
SELECT feed_id, station_key, trainline_station_id, 'code' AS match_kind FROM code_matches
UNION ALL
SELECT feed_id, station_key, trainline_station_id, 'name and distance' FROM name_distance_matches;

-- Numbers the feed stations, so the grouping step can work on integers.
CREATE TABLE feed_station_numbers AS
SELECT CAST(row_number() OVER (ORDER BY feed_id, station_key) - 1 AS INTEGER)
           AS feed_station_number,
       feed_id,
       station_key
FROM feed_stations;

-- Pairs of feed stations that describe the same station, one row per pair and reason. The
-- builder joins every connected set of stations into one bundle station. Stations of different
-- feeds join when they lie within station_merge_radius_meters. Stations of feeds that share a
-- key namespace join when their keys are equal, and stations join when they match the same
-- Trainline station. The configuration can link further stations.
CREATE TABLE station_group_links AS
WITH numbered_stations AS (
    SELECT numbers.feed_station_number,
           stations.feed_id,
           stations.station_key,
           stations.latitude,
           stations.longitude,
           feed_config.station_key_namespace,
           matches.trainline_station_id,
           getvariable('station_merge_radius_meters') / 111320.0 AS latitude_margin,
           getvariable('station_merge_radius_meters') / 111320.0
               / greatest(cos(radians(stations.latitude)), 0.05) AS longitude_margin
    FROM feed_stations AS stations
    JOIN feed_station_numbers AS numbers USING (feed_id, station_key)
    JOIN feed_config USING (feed_id)
    LEFT JOIN station_matches AS matches USING (feed_id, station_key)
)
SELECT first.feed_station_number AS first_station,
       second.feed_station_number AS second_station,
       'distance' AS link_kind
FROM numbered_stations AS first
JOIN numbered_stations AS second
  ON second.latitude BETWEEN first.latitude - first.latitude_margin
                         AND first.latitude + first.latitude_margin
 AND second.longitude BETWEEN first.longitude - first.longitude_margin
                          AND first.longitude + first.longitude_margin
WHERE first.feed_id < second.feed_id
  AND haversine_meters(first.latitude, first.longitude, second.latitude, second.longitude)
      <= getvariable('station_merge_radius_meters')
UNION ALL
SELECT first.feed_station_number, second.feed_station_number, 'shared key'
FROM numbered_stations AS first
JOIN numbered_stations AS second
  ON second.station_key_namespace = first.station_key_namespace
 AND second.station_key = first.station_key
WHERE first.feed_station_number < second.feed_station_number
UNION ALL
SELECT first.feed_station_number, second.feed_station_number, 'Trainline station'
FROM numbered_stations AS first
JOIN numbered_stations AS second USING (trainline_station_id)
WHERE first.feed_station_number < second.feed_station_number
UNION ALL
SELECT first.feed_station_number, second.feed_station_number, 'configured link'
FROM configured_station_links AS links
JOIN feed_station_numbers AS first
  ON first.feed_id = links.first_feed_id AND first.station_key = links.first_station_key
JOIN feed_station_numbers AS second
  ON second.feed_id = links.second_feed_id AND second.station_key = links.second_station_key;
