use btt_model::{RideDescription, RunDescription};
use chrono::NaiveDateTime;

use super::*;

/// The model at its prior, without the seed observations.
fn prior_model() -> PriceModel {
    PriceModel::from_files(
        crate::PRICE_MODEL_TOML,
        crate::OPERATORS_TOML,
        crate::TARIFFS_TOML,
    )
    .unwrap()
}

/// Returns a day of 2026 by its number in the year.
fn day(ordinal: u32) -> NaiveDate {
    NaiveDate::from_yo_opt(2026, ordinal).unwrap()
}

/// A ride inside one country, or across a border when the countries differ.
fn ride<'a>(
    operator: &'a str,
    category: &'a str,
    from: &'a str,
    to: &'a str,
    kilometres: f64,
) -> RideFacts<'a> {
    RideFacts {
        from_country: Some(from),
        to_country: Some(to),
        operator,
        category,
        distance_kilometres: kilometres,
        track_length: None,
        offers_berths: false,
        train: "",
        date: None,
        from_station: "",
        to_station: "",
        from_region: "",
        from_coordinates: None,
        to_coordinates: None,
    }
}

/// A live price of a single ride.
fn observation(ride: &RideFacts<'_>, euro: f64, looked_up_on: NaiveDate) -> PriceObservation {
    // Test distances are whole kilometres well inside `u32` metres.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let distance_metres = (ride.distance_kilometres * 1000.0) as u32;
    PriceObservation {
        run: RunDescription {
            from_station: "A".into(),
            to_station: "B".into(),
            local_departure: NaiveDateTime::new(looked_up_on, chrono::NaiveTime::MIN),
            rides: vec![RideDescription {
                operator: ride.operator.into(),
                category: ride.category.into(),
                from_country: ride.from_country.map(Into::into),
                to_country: ride.to_country.map(Into::into),
                distance_metres,
                track_length: None,
                offers_berths: ride.offers_berths,
                train: ride.train.into(),
                from_region: ride.from_region.into(),
            }],
        },
        price: EuroCents::from_euro(euro),
        original: None,
        looked_up_on,
        source: "Test".into(),
        fare_kind: FareKind::Unknown,
    }
}

/// Returns the median estimate of a single ride.
fn median(model: &PriceModel, ride: &RideFacts<'_>) -> f64 {
    model.estimate(&[*ride]).unwrap().median
}

#[test]
fn the_bundled_model_loads() {
    let model = PriceModel::bundled().unwrap();
    let price = model
        .price(&[ride("db-fernverkehr", "ICE", "DE", "DE", 300.0)])
        .unwrap();
    assert!(price.low < price.high);
    assert_eq!(price.kind, PriceKind::Range);
}

#[test]
fn the_bundled_model_prices_the_acela_above_the_northeast_regional() {
    let model = PriceModel::bundled().unwrap();
    let kilometres = 361.0;
    let regional = median(
        &model,
        &ride("amtrak", "Northeast Regional", "US", "US", kilometres),
    );
    let acela = median(&model, &ride("amtrak", "Acela", "US", "US", kilometres));
    assert!(acela > 2.0 * regional, "{acela} and {regional}");
}

#[test]
fn the_czech_prior_reproduces_the_basic_fare() {
    let model = prior_model();
    // A long-distance kind has no offset, and a ride without an operator has no operator
    // terms, so the median is the country level.
    for (kilometres, crowns) in [(25.0, 68.0), (100.0, 221.0), (250.0, 527.0)] {
        let euro = median(&model, &ride("", "IC", "CZ", "CZ", kilometres));
        let tariff = crowns * 0.040_938;
        assert!(
            (euro / tariff - 1.0).abs() < 0.02,
            "{kilometres} km gives {euro} instead of {tariff}"
        );
    }
}

#[test]
fn the_slope_of_a_country_lowers_its_price_per_kilometre_on_long_trips() {
    let model = prior_model();
    let euro_per_kilometre = |country, kilometres| {
        median(&model, &ride("", "", country, country, kilometres)) / kilometres
    };
    let american_ratio = euro_per_kilometre("US", 5000.0) / euro_per_kilometre("US", 350.0);
    let german_ratio = euro_per_kilometre("DE", 5000.0) / euro_per_kilometre("DE", 350.0);
    assert!((0.4..0.5).contains(&american_ratio), "{american_ratio}");
    assert!((0.9..1.0).contains(&german_ratio), "{german_ratio}");
}

#[test]
fn the_range_of_a_trip_across_north_america_stays_bounded() {
    let model = prior_model();
    let estimate = model
        .estimate(&[ride("amtrak", "Southwest Chief", "US", "US", 5000.0)])
        .unwrap();
    assert!(estimate.high / estimate.low < 10.0, "{estimate:?}");
}

#[test]
fn an_observation_moves_the_estimate_towards_it() {
    let mut model = prior_model();
    let ice = ride("db-fernverkehr", "ICE", "DE", "DE", 400.0);
    let before = median(&model, &ice);
    let observed = before * 1.5;
    model.observe(&observation(&ice, observed, day(10)));
    let after = median(&model, &ice);
    assert!(after > before && after < observed, "{before} -> {after}");
    for _ in 0..30 {
        model.observe(&observation(&ice, observed, day(10)));
    }
    assert!((median(&model, &ice) / observed - 1.0).abs() < 0.05);
    assert_eq!(model.observation_count(), 31);
}

#[test]
fn an_operator_without_observations_takes_the_level_of_its_country() {
    let mut model = prior_model();
    let db = ride("db-fernverkehr", "IC", "DE", "DE", 300.0);
    let other = ride("some-new-operator", "IC", "DE", "DE", 300.0);
    let before = median(&model, &other);
    for _ in 0..20 {
        model.observe(&observation(&db, median(&model, &db) * 1.6, day(5)));
    }
    let after = median(&model, &other);
    assert!(after > before * 1.3, "{before} -> {after}");
    let estimate = model.estimate(&[other]).unwrap();
    assert_eq!(estimate.operator_observations, 0);
    assert_eq!(estimate.country_observations, 20);
}

#[test]
fn the_shape_carries_over_to_a_country_with_one_kind_observed() {
    let mut model = prior_model();
    // In Germany, high-speed trains cost twice as much as regional ones.
    for kilometres in [100.0, 200.0, 400.0] {
        let fast = ride("db-fernverkehr", "ICE", "DE", "DE", kilometres);
        let slow = ride("db-regio", "RE", "DE", "DE", kilometres);
        for _ in 0..10 {
            model.observe(&observation(&fast, 0.24 * kilometres, day(5)));
            model.observe(&observation(&slow, 0.12 * kilometres, day(5)));
        }
    }
    // Austria has only regional prices, at half the German level.
    for kilometres in [100.0, 200.0] {
        let slow = ride("oebb", "REX", "AT", "AT", kilometres);
        for _ in 0..10 {
            model.observe(&observation(&slow, 0.06 * kilometres, day(5)));
        }
    }
    // Austrian high-speed trains have no observations of their own.
    let fast = median(&model, &ride("oebb", "ICE", "AT", "AT", 200.0));
    let slow = median(&model, &ride("oebb", "REX", "AT", "AT", 200.0));
    let ratio = fast / slow;
    assert!(
        ratio > 1.5,
        "the ratio of high speed to regional is {ratio}"
    );
}

#[test]
fn many_observations_on_one_day_do_not_age_the_others() {
    let mut model = prior_model();
    // No length tariff covers this category, so a live price changes its median.
    let rare = ride("pkp-intercity", "EIC", "PL", "PL", 300.0);
    model.observe(&observation(&rare, median(&model, &rare) * 2.0, day(20)));
    let learned = median(&model, &rare);
    // Prices of another operator that match the model exactly change no mean, and on the same
    // day they make nothing older.
    let busy = ride("sbb", "IC", "CH", "CH", 150.0);
    for _ in 0..50 {
        let at_median = median(&model, &busy);
        model.observe(&observation(&busy, at_median, day(20)));
    }
    let after = median(&model, &rare);
    assert!((after / learned - 1.0).abs() < 0.01, "{learned} -> {after}");
}

#[test]
fn forgetting_follows_the_days_that_pass() {
    let mut model = prior_model();
    // No length tariff covers this category, so a live price changes its median.
    let rare = ride("pkp-intercity", "EIC", "PL", "PL", 300.0);
    let prior = median(&model, &rare);
    for _ in 0..10 {
        model.observe(&observation(&rare, prior * 2.0, day(1)));
    }
    let deviation = |model: &PriceModel| (median(model, &rare) / prior).ln();
    let fresh = deviation(&model);
    let mut half_life_later = model.clone();
    half_life_later.advance_to(day(1 + 182));
    let mut much_later = model.clone();
    much_later.advance_to(NaiveDate::from_ymd_opt(2036, 1, 1).unwrap());
    assert!(fresh > deviation(&half_life_later));
    assert!(deviation(&half_life_later) > 0.2);
    assert!(deviation(&much_later).abs() < 0.01);
}

#[test]
fn replaying_the_same_observations_gives_the_same_model() {
    let rides = [
        ride("sbb", "IC", "CH", "CH", 120.0),
        ride("trenitalia", "FR", "IT", "IT", 500.0),
        ride("oebb", "RJX", "AT", "DE", 300.0),
    ];
    let replay = || {
        let mut model = prior_model();
        for (index, ride) in rides.iter().enumerate() {
            let offset = u32::try_from(index).unwrap();
            model.observe(&observation(
                ride,
                40.0 + 10.0 * f64::from(offset),
                day(3 + offset),
            ));
        }
        model
    };
    let (first, second) = (replay(), replay());
    for ride in &rides {
        assert_eq!(first.estimate(&[*ride]), second.estimate(&[*ride]));
    }
}

#[test]
fn an_outlier_moves_the_estimate_less_than_its_size() {
    let mut model = prior_model();
    let ice = ride("db-fernverkehr", "ICE", "DE", "DE", 400.0);
    let before = median(&model, &ice);
    model.observe(&observation(&ice, before * 1000.0, day(4)));
    let after = median(&model, &ice);
    // The model has no observation of the country yet, so its terms are wide and the price
    // moves some way. It still moves by less than a third of the outlier on the log scale.
    assert!(
        (after / before).ln() < 1000.0_f64.ln() / 3.0,
        "{before} -> {after}"
    );
}

#[test]
fn free_prices_and_empty_runs_teach_nothing() {
    let mut model = prior_model();
    let ride = ride("cfl", "RE", "LU", "LU", 40.0);
    assert!(!model.observe(&observation(&ride, 0.0, day(4))));
    assert!(model.estimate(&[]).is_none());
    assert_eq!(model.observation_count(), 0);
}

#[test]
fn the_kind_of_a_train_follows_its_category_operator_and_berths() {
    let model = prior_model();
    let kind = |operator: &str, category: &str, berths: bool| {
        model.config.kind_of(operator, category, berths)
    };
    assert_eq!(kind("db-fernverkehr", "ICE", false), TrainKind::HighSpeed);
    assert_eq!(kind("sncf", "Intercités", false), TrainKind::LongDistance);
    assert_eq!(kind("regiojet", "RJ", false), TrainKind::LongDistance);
    assert_eq!(
        kind("ouigo", "OUIGO Train Classique", false),
        TrainKind::HighSpeed
    );
    assert_eq!(kind("oebb", "RJX", true), TrainKind::Night);
    assert_eq!(kind("sbb", "S", false), TrainKind::Regional);
}

#[test]
fn a_run_takes_its_fastest_kind_and_notices_a_border() {
    let model = prior_model();
    let rides = [
        ride("db-regio", "RE", "DE", "DE", 50.0),
        ride("sncf", "TGV INOUI", "DE", "FR", 450.0),
    ];
    let summary = model.run_summary(&rides).unwrap();
    assert_eq!(summary.kind, TrainKind::HighSpeed);
    assert_eq!(summary.operator, "sncf");
    assert_eq!(summary.country.as_deref(), Some("FR"));
    assert!(summary.crosses_border);
    assert!((summary.kilometres - 500.0).abs() < 1e-9);
}

#[test]
fn a_run_inside_one_country_takes_its_level_whoever_runs_it() {
    let model = prior_model();
    let summary = model
        .run_summary(&[ride("db-fernverkehr", "ICE", "CH", "CH", 40.0)])
        .unwrap();
    assert_eq!(summary.country.as_deref(), Some("CH"));
    assert!(!summary.crosses_border);
}

#[test]
fn the_range_holds_the_interval_share() {
    assert!((standard_normal_quantile(0.9) - 1.281_551_565_5).abs() < 1e-6);
    assert!((standard_normal_quantile(0.5)).abs() < 1e-9);
    assert!((standard_normal_quantile(0.01) + 2.326_347_874).abs() < 1e-6);
}

#[test]
fn seed_lines_parse_as_observations() {
    let line = serde_json::to_string(&observation(
        &ride("sbb", "IC", "CH", "CH", 100.0),
        30.0,
        day(2),
    ))
    .unwrap();
    let observations = seed_observations(&format!("{line}\n\n{line}\n")).unwrap();
    assert_eq!(observations.len(), 2);
    assert!(seed_observations("not json").is_err());
}

#[test]
fn the_note_of_a_price_names_its_basis() {
    let mut model = prior_model();
    let ice = ride("db-fernverkehr", "ICE", "DE", "DE", 400.0);
    let note = model.price(&[ice]).unwrap().source.note;
    assert!(note.contains("no live prices for this country"), "{note}");
    model.observe(&observation(&ice, 50.0, day(4)));
    let note = model.price(&[ice]).unwrap().source.note;
    assert!(note.contains("1 live price of db-fernverkehr"), "{note}");
}

#[test]
fn the_table_prices_single_rides_as_the_model_estimates_them() {
    let model = PriceModel::bundled().unwrap();
    // The classes the bundle prices, with countries the model knows and one it does not.
    let classes = [
        ("db-fernverkehr", "ICE", false, Some("DE")),
        ("oebb", "RJX", false, Some("AT")),
        ("oebb", "NJ", true, Some("AT")),
        // A fixed fare with learned knots, and one with a length tariff.
        ("ns", "Intercity", false, Some("NL")),
        ("koleje-wielkopolskie", "R", false, Some("PL")),
        ("cfl", "RE", false, Some("LU")),
        ("renfe", "ALVIA", false, Some("ES")),
        ("snalltaget", "NJ", true, Some("SE")),
        ("db-fernverkehr", "ICE", false, None),
    ];
    let table = crate::price_table::PriceTable::from_model(
        &model,
        &classes
            .iter()
            .map(
                |&(operator, category, offers_berths, country)| crate::price_table::RouteClass {
                    operator: operator.into(),
                    category: category.into(),
                    offers_berths,
                    country: country.map(Into::into),
                },
            )
            .collect::<Vec<_>>(),
    );
    // A small deterministic generator of distances, from 5 km to 1500 km.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut distance = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        #[expect(clippy::cast_precision_loss)]
        let share = (state >> 33) as f64 / f64::from(u32::MAX);
        5.0 + share * 1495.0
    };
    for (&(operator, category, offers_berths, country), row) in classes.iter().zip(table.rows()) {
        for _ in 0..125 {
            let kilometres = distance();
            let facts = [RideFacts {
                from_country: country,
                to_country: country,
                operator,
                category,
                distance_kilometres: kilometres,
                track_length: None,
                offers_berths,
                train: "",
                date: None,
                from_station: "",
                to_station: "",
                from_region: "",
                from_coordinates: None,
                to_coordinates: None,
            }];
            let estimate = model.estimate(&facts).unwrap().median;
            let tabled = row.price_euro(kilometres);
            let share = (tabled - estimate) / estimate;
            assert!(
                share.abs() < 1e-9,
                "{operator} {category} at {kilometres:.0} km: table {tabled:.4}, estimate {estimate:.4}"
            );
        }
    }
}

/// A German ICE ride with a train name, which leaves on the given day.
fn named_ride(train: &str, kilometres: f64, date: NaiveDate) -> RideFacts<'_> {
    RideFacts {
        train,
        date: Some(date),
        from_station: "",
        to_station: "",
        from_region: "",
        ..ride("db-fernverkehr", "ICE", "DE", "DE", kilometres)
    }
}

/// Returns the width of the range of an estimate in log space.
fn log_width(estimate: &PriceEstimate) -> f64 {
    (estimate.high / estimate.low).ln()
}

/// A model that has seen a high price for a ride of a named train, and the same model with that
/// run forgotten, so the two differ only in the shared train term.
fn models_with_and_without_the_live_run() -> (PriceModel, PriceModel) {
    let mut with = prior_model();
    let seen = named_ride("ICE 848", 270.0, day(100));
    assert!(with.observe(&observation(&seen, 250.0, day(100))));
    let mut without = with.clone();
    without.live_runs.clear();
    (with, without)
}

#[test]
fn a_run_on_the_same_train_leans_on_its_live_price() {
    let (with, without) = models_with_and_without_the_live_run();
    let run = [
        named_ride("ICE 848", 270.0, day(100)),
        named_ride("IC 28470", 50.0, day(100)),
    ];
    let leaning = with.estimate(&run).unwrap();
    let alone = without.estimate(&run).unwrap();
    assert_eq!(leaning.shared_trains, ["ICE 848"]);
    assert_eq!(alone.shared_trains, [] as [SmolStr; 0]);
    // The price was far above the prior, so the median rises and the range narrows.
    assert!(leaning.median > alone.median);
    assert!(log_width(&leaning) < 0.9 * log_width(&alone));
}

#[test]
fn the_same_run_leans_harder_than_a_run_that_shares_a_small_part() {
    let (with, without) = models_with_and_without_the_live_run();
    let same = [named_ride("ICE 848", 270.0, day(100))];
    let small_share = [
        named_ride("ICE 848", 270.0, day(100)),
        named_ride("ICE 1", 700.0, day(100)),
    ];
    let narrowing = |run: &[RideFacts<'_>]| {
        log_width(&with.estimate(run).unwrap()) / log_width(&without.estimate(run).unwrap())
    };
    assert!(narrowing(&same) < narrowing(&small_share));
    assert!(narrowing(&small_share) < 1.0);
}

#[test]
fn a_live_price_of_another_day_or_other_trains_changes_nothing() {
    let (with, without) = models_with_and_without_the_live_run();
    let next_day = [named_ride("ICE 848", 270.0, day(101))];
    let other_train = [named_ride("ICE 849", 270.0, day(100))];
    let unnamed = [ride("db-fernverkehr", "ICE", "DE", "DE", 270.0)];
    for run in [&next_day[..], &other_train[..], &unnamed[..]] {
        assert_eq!(with.estimate(run), without.estimate(run));
    }
}

#[test]
fn the_noise_keeps_a_floor_when_the_runs_are_the_same() {
    let (with, without) = models_with_and_without_the_live_run();
    let same = [named_ride("ICE 848", 270.0, day(100))];
    let leaning = with.estimate(&same).unwrap();
    let alone = without.estimate(&same).unwrap();
    // A common share below 1 leaves some noise, so the range never collapses.
    assert!(log_width(&leaning) > 0.2 * log_width(&alone));
}

#[test]
fn live_runs_that_have_left_are_forgotten() {
    let (mut with, _) = models_with_and_without_the_live_run();
    with.advance_to(day(101));
    assert!(with.live_runs.is_empty());
}

#[test]
fn a_price_for_the_same_trains_and_day_replaces_the_earlier_one() {
    let mut model = prior_model();
    let seen = named_ride("ICE 848", 270.0, day(100));
    model.observe(&observation(&seen, 250.0, day(99)));
    model.observe(&observation(&seen, 240.0, day(100)));
    assert_eq!(model.live_runs.len(), 1);
}

/// A ride of a Dutch intercity between two named stations.
fn intercity_between<'a>(from_station: &'a str, to_station: &'a str) -> RideFacts<'a> {
    RideFacts {
        from_station,
        to_station,
        from_region: "",
        ..ride("ns", "Intercity", "NL", "NL", 80.0)
    }
}

/// A live price of the intercity between Utrecht and Zwolle.
fn intercity_observation(euro: f64, looked_up_on: NaiveDate) -> PriceObservation {
    let mut live = observation(
        &ride("ns", "Intercity", "NL", "NL", 80.0),
        euro,
        looked_up_on,
    );
    live.run.from_station = "Utrecht Centraal".into();
    live.run.to_station = "Zwolle".into();
    live
}

#[test]
fn the_pricing_class_follows_the_first_matching_rule() {
    let model = prior_model();
    assert_eq!(model.pricing_of("ns", "Intercity"), PricingClass::Fixed);
    assert_eq!(model.pricing_of("ns", "ICE"), PricingClass::Dynamic);
    assert_eq!(model.pricing_of("ns", "ice"), PricingClass::Dynamic);
    assert_eq!(
        model.pricing_of("some-new-operator", "Intercity"),
        PricingClass::Dynamic
    );
}

#[test]
fn the_last_live_price_of_a_fixed_route_sets_its_estimate() {
    let mut model = prior_model();
    let route = intercity_between("Utrecht Centraal", "Zwolle");
    let before = model.estimate(&[route]).unwrap();
    assert_eq!(before.pricing, PricingClass::Fixed);
    assert_eq!(before.basis, EstimateBasis::Terms);
    model.observe(&intercity_observation(18.9, day(10)));
    model.observe(&intercity_observation(19.4, day(11)));
    let after = model.estimate(&[route]).unwrap();
    assert_eq!(after.basis, EstimateBasis::LastRoutePrice);
    assert!((after.median - 19.4).abs() < 1e-9, "{}", after.median);
    assert!(log_width(&after) < 0.2 * log_width(&before));
    // The route key has no direction, so the way back has the same price.
    let back = model
        .estimate(&[intercity_between("Zwolle", "Utrecht Centraal")])
        .unwrap();
    assert_eq!(back.basis, EstimateBasis::LastRoutePrice);
    // Another route of the operator only learns through the terms.
    let other = model
        .estimate(&[intercity_between("Utrecht Centraal", "Amersfoort Centraal")])
        .unwrap();
    assert_eq!(other.basis, EstimateBasis::Terms);
}

#[test]
fn a_live_price_of_a_dynamic_fare_does_not_set_its_route() {
    let mut model = prior_model();
    let mut live = intercity_observation(19.4, day(10));
    live.run.rides[0].category = "ICE".into();
    assert!(model.observe(&live));
    let route = RideFacts {
        category: "ICE",
        ..intercity_between("Utrecht Centraal", "Zwolle")
    };
    assert_eq!(
        model.estimate(&[route]).unwrap().basis,
        EstimateBasis::Terms
    );
    // The regional train of the same operator on that route has no fixed price yet.
    assert_eq!(
        model
            .estimate(&[intercity_between("Utrecht Centraal", "Zwolle")])
            .unwrap()
            .basis,
        EstimateBasis::Terms
    );
}

#[test]
fn a_ride_without_station_names_has_no_route() {
    let mut model = prior_model();
    model.observe(&intercity_observation(19.4, day(10)));
    let estimate = model
        .estimate(&[ride("ns", "Intercity", "NL", "NL", 80.0)])
        .unwrap();
    assert_eq!(estimate.basis, EstimateBasis::Terms);
}

#[test]
fn a_saver_fare_on_a_fixed_route_keeps_the_last_fixed_price() {
    let mut model = prior_model();
    model.observe(&intercity_observation(19.4, day(10)));
    let mut saver = intercity_observation(9.7, day(11));
    saver.fare_kind = FareKind::Saver;
    assert!(model.observe(&saver));
    let estimate = model
        .estimate(&[intercity_between("Utrecht Centraal", "Zwolle")])
        .unwrap();
    assert!((estimate.median - 19.4).abs() < 1e-9, "{}", estimate.median);
}

#[test]
fn an_observation_without_a_fare_kind_has_an_unknown_kind() {
    let mut line = serde_json::to_value(intercity_observation(19.4, day(10))).unwrap();
    line.as_object_mut().unwrap().remove("fare_kind");
    let observation: PriceObservation = serde_json::from_value(line).unwrap();
    assert_eq!(observation.fare_kind, FareKind::Unknown);
}

/// Returns a ride of 95 kilometres that the length tariff of Koleje Wielkopolskie covers.
fn covered_ride<'a>() -> RideFacts<'a> {
    ride(
        "koleje-wielkopolskie",
        "Koleje Wielkopolskie",
        "PL",
        "PL",
        95.0,
    )
}

/// Returns the price in euro that the length tariff has for `covered_ride`, which is 29.70 zloty for
/// 91 to 100 kilometres.
fn covered_ride_tariff() -> f64 {
    29.7 * crate::tariff::exchange_rates(crate::TARIFFS_TOML)
        .unwrap()
        .pln_to_eur
}

/// Returns the fifth day of January of a year.
fn start_of(year: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, 1, 5).unwrap()
}

#[test]
fn a_length_tariff_is_the_prior_of_a_fixed_fare() {
    let mut model = prior_model();
    let (covered, tariff) = (covered_ride(), covered_ride_tariff());
    let estimate = model.estimate(&[covered]).unwrap();
    assert_eq!(estimate.basis, EstimateBasis::LengthTariff);
    assert!((estimate.median / tariff - 1.0).abs() < 1e-9);
    // Prices in the year of the tariff change the estimate by less than one percent.
    for _ in 0..5 {
        assert!(model.observe(&observation(&covered, tariff * 1.03, day(200))));
    }
    let corrected = median(&model, &covered) / tariff;
    assert!(corrected > 1.0 && corrected < 1.01, "{corrected}");
}

#[test]
fn a_few_prices_teach_the_rise_of_a_length_tariff() {
    let mut model = prior_model();
    let (covered, tariff) = (covered_ride(), covered_ride_tariff());
    model.observe(&observation(&covered, tariff, day(200)));
    for _ in 0..3 {
        model.observe(&observation(&covered, tariff * 1.06, start_of(2027)));
    }
    let risen = |model: &PriceModel| median(model, &covered) / tariff;
    assert!((risen(&model) - 1.06).abs() < 0.01, "{}", risen(&model));
    // The rise is a change of the whole tariff, so it holds at another distance.
    let longer = ride("koleje-wielkopolskie", "R", "PL", "PL", 45.0);
    let factor = median(&model, &longer) / median(&prior_model(), &longer);
    assert!((factor - 1.06).abs() < 0.01, "{factor}");
    // The rise stays in the estimate at the start of the year after it.
    model.advance_to(NaiveDate::from_ymd_opt(2027, 12, 31).unwrap());
    let before = risen(&model);
    model.advance_to(NaiveDate::from_ymd_opt(2028, 1, 1).unwrap());
    assert!(before > 1.03);
    assert!((risen(&model) - before).abs() < 0.001);
}

#[test]
fn a_price_of_another_fare_does_not_correct_a_length_tariff() {
    let mut model = prior_model();
    let (covered, tariff) = (covered_ride(), covered_ride_tariff());
    model.advance_to(start_of(2027));
    for _ in 0..5 {
        model.observe(&observation(&covered, tariff * 0.6, start_of(2027)));
    }
    let corrected = median(&model, &covered) / tariff;
    assert!((corrected - 1.0).abs() < 0.01, "{corrected}");
}

#[test]
fn a_few_prices_teach_the_rise_of_a_fixed_fare_without_a_length_tariff() {
    let intercity = ride("ns", "Intercity", "NL", "NL", 80.0);
    let mut model = PriceModel::bundled().unwrap();
    let before = median(&model, &intercity);
    for _ in 0..5 {
        model.observe(&observation(&intercity, before * 1.06, start_of(2027)));
    }
    let year = Feature::OperatorYear("ns".into(), 2027);
    assert!(model.mean_of(&year) > 0.02, "{}", model.mean_of(&year));
    // The year term holds for the operator, so the estimate of a shorter ride rises too.
    let shorter = ride("ns", "Intercity", "NL", "NL", 30.0);
    let factor = median(&model, &shorter) / median(&PriceModel::bundled().unwrap(), &shorter);
    assert!(factor > 1.02, "{factor}");
}

#[test]
fn the_knots_learn_the_distance_curve_of_an_operator() {
    let mut model = prior_model();
    let at = |kilometres| ride("ns", "Intercity", "NL", "NL", kilometres);
    // The prices have a step between 60 and 80 kilometres, which no smooth term has.
    let prices = [
        (20.0, 6.0),
        (40.0, 10.0),
        (60.0, 14.0),
        (80.0, 21.0),
        (120.0, 28.0),
    ];
    for _ in 0..40 {
        for (kilometres, euro) in prices {
            model.observe(&observation(&at(kilometres), euro, day(10)));
        }
    }
    for (kilometres, euro) in prices {
        let factor = median(&model, &at(kilometres)) / euro;
        assert!((factor - 1.0).abs() < 0.03, "{kilometres} km: {factor}");
    }
}

#[test]
fn the_shortest_track_length_is_the_distance_of_a_ride() {
    let model = PriceModel::bundled().unwrap();
    let line = ride("ns", "Intercity", "NL", "NL", 60.0);
    let track = RideFacts {
        track_length: Some(RideTrackLength {
            along_stops_metres: 90_000,
            shortest_metres: 80_000,
        }),
        ..line
    };
    let same_length = ride("ns", "Intercity", "NL", "NL", 80.0);
    assert!(median(&model, &track) > median(&model, &line));
    assert!((median(&model, &track) / median(&model, &same_length) - 1.0).abs() < 1e-9);
}

#[test]
fn a_live_price_of_a_covered_run_changes_the_price_table() {
    let mut model = prior_model();
    let covered = covered_ride();
    let class = RouteClass {
        operator: covered.operator.into(),
        category: covered.category.into(),
        offers_berths: false,
        country: Some("PL".into()),
    };
    let before = model.price_row(&class).price_euro(95.0);
    assert!((before / covered_ride_tariff() - 1.0).abs() < 1e-9);
    for _ in 0..5 {
        model.observe(&observation(&covered, before * 1.05, start_of(2027)));
    }
    let after = model.price_row(&class).price_euro(95.0);
    assert!((after / before - 1.05).abs() < 0.01, "{before} and {after}");
}

#[test]
fn a_run_without_a_covering_length_tariff_uses_the_price_levels() {
    let abroad = RideFacts {
        to_country: Some("DE"),
        ..covered_ride()
    };
    let estimate = prior_model().estimate(&[abroad]).unwrap();
    assert_eq!(estimate.basis, EstimateBasis::Terms);
}

#[test]
fn prices_in_one_region_move_that_region_most() {
    let mut model = prior_model();
    let regional = |region| RideFacts {
        from_region: region,
        ..ride("trenitalia", "REG", "IT", "IT", 60.0)
    };
    let (lombardy, campania) = (regional("ITC4"), regional("ITF3"));
    let prior = median(&model, &lombardy);
    // Prices at the prior in Campania keep the terms of the country near the prior, so the
    // difference between the two regions is left to the region terms.
    for day_number in 1..=10 {
        model.observe(&observation(&lombardy, prior * 1.5, day(day_number)));
        model.observe(&observation(&campania, prior, day(day_number)));
    }
    let lombardy_shift = (median(&model, &lombardy) / prior).ln();
    let campania_shift = (median(&model, &campania) / prior).ln();
    assert!(
        lombardy_shift > campania_shift + 0.1,
        "{lombardy_shift} and {campania_shift}"
    );
}
