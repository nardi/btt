# The ticket price model in BTT

This document explains how BTT estimates the price of a train ticket when it has no live price for it. We start with what exactly the model estimates, and with the form of the model. Then we describe the prior of the model and how the model learns from the live prices the app sees. After that we measure how well it does on the prices we have. The last part lists what the model leaves out.

## The estimate

When the app prices a trip, the ticket optimizer looks at every run of consecutive rides within a day, because a single ticket can cover several trains. For each run it asks a list of price sources in turn, and the first source that knows the run gives the price. Travel inside Luxembourg is free, so that source comes first. Next comes the ČD basic fare, which prices domestic runs in Czechia. The published fares of the North American commuter railways follow, as "Published commuter fares" describes. The price model is the last source in the list, so it has to price every run that the others leave.

What should the model estimate? We choose the lowest single fare for one adult in second class, because that is what the booking sites return. DB, ÖBB and SBB show the lowest price for a connection, and Trenitalia, Renfe and the others show their lowest offer. A single number would hide how unsure the model is, so the estimate is a range that should hold 80 percent of such fares. The optimizer decides with the middle of the range, as it does with every other range.

The app also looks up live prices for the tickets it shows, and each live price becomes an observation that the model learns from. Over time the model therefore gets best at the trains the traveller looks at.

## Published commuter fares

Ten commuter railways in the United States and Canada publish a fare for every pair of fare zones in their GTFS feeds. These are GO Transit, the MBTA, SEPTA, Metrolink, Caltrain, Metra, the South Shore Line, SunRail, COASTER and Sounder. A run of one of these railways has its published one-way adult fare, so the model does not estimate it. The fare has the currency of the railway beside the price in euro.

A run has the fare from its first station to its last one. The MBTA, Metra and Sounder are an exception, because their feeds allow no change of train on one ticket. A run of theirs with several trains has one ticket for each train. A station matches a station of the fare table within 500 m. A ride whose station has no match, or whose pair of stations has no fare, goes to the next price source. SEPTA has lower fares on weekends, and the date of the ride selects the fare. Fares for holidays, passes, round trips and reduced fares are not in the data.

The planner searches with one price curve per operator and category, which depends on the distance alone. For a railway with published fares the curve holds its usual fare at each distance. The fare of a particular pair of stations can differ from the curve, and the ticket then shows the published fare.

The data is in `data/fares/commuter_fares.jsonl`. To extract it from the feeds in the cache of `btt-builder`, run:

```sh
cargo run -p btt-builder --no-default-features --example commuter_fares -- <cache>/feeds data/fares/commuter_fares.jsonl
```

The data does not update itself, so a change of a fare reaches the app only after a new extraction.

## The model

### Model form

The model has a prior and a learned part. The prior is what the model knows about a run without any live price, such as the published tariff of the operator. The learned part is a set of corrections to that prior, which the model estimates from live prices. This form applies to every operator.

The prior of a run comes from one of two sources.

| Runs | Prior | Terms that learn from prices |
|---|---|---|
| Runs with a fixed fare that a published length tariff covers | The price in the tariff of the operator, at the track length of the run | For each operator, a level, a distance curve with 13 knots and a step per year |
| All other runs | Price levels, which are a sum of terms for the country, the operator, the kind of train and the category | The same terms. For each operator with fixed fares, also a distance curve with 13 knots and a step per year |

The learned part is a Bayesian linear regression on the logarithm of the price. Every price updates it one at a time, whether the price is from the seed or from a lookup in the app. This is online Bayesian updating. The standard deviation of a term in the prior sets how far a few prices can move the term. A published tariff is reliable, so its corrections have small standard deviations. The price levels are rough, so their terms have larger ones. As more prices of an operator arrive, the estimate depends less on the prior.

The two priors differ in one step of the update. "Noise and outliers" describes how the model treats a price that is far from its estimate, and that treatment depends on the prior.

A new operator needs no code. Without any data about it, its runs have the price levels of its country and its kind of train. A `[[length_tariff]]` table and a pricing rule give it a tariff as its prior.

### A run as the model sees it

A run can be long and mix several trains, but the model reduces it to four facts.

1. **Operator.** The operator of the longest ride, such as `db-fernverkehr` or `regiojet`. `data/operators.toml` gives every ride its operator from the agency of its trip.
2. **Kind of train.** One of high speed, long distance, regional, night and bus. A run takes the kind of its fastest train, and a train with couchettes or sleepers makes it a night run.
3. **Country.** For a run inside one country this is that country, whoever runs the trains. A German ICE between Basel and Olten costs what Swiss trains cost. For a run across a border it is the home country of the operator, which usually sells the ticket.
4. **Distance.** The total length of the rides. The length of a ride is the shortest route over the tracks between its two stations. A ride without a track length has the length of its line. The model also notes whether the run crosses a border, because international tickets often cost extra.

The kind comes from `data/fares/price_model.toml`, which lists the categories of each kind. For example, `ICE`, `TGV INOUI` and `FR` are high speed, and `IC`, `EC` and `RJX` are long distance. Categories compare without regard to case, and a rule can be limited to some operators. When no rule matches, an operator can have a kind of its own, such as high speed for every OUIGO train. Everything else counts as regional. That sounds crude, but it is the right answer for the hundreds of local categories in the timetable feeds.

### Pricing classes

Each run also has a pricing class, which is fixed or dynamic. A fixed fare comes from a tariff, so every lookup of the same route in the same direction gives the same price on any day until the tariff changes. A dynamic fare changes with the day of travel and with the demand. The class belongs to the operator and the category, because most operators sell both. Trenitalia, for example, sells fixed regional fares on `REG` trains and dynamic fares on `FR` trains.

The `[[pricing_rule]]` entries in `data/fares/price_model.toml` set the class from the operator and the category of the longest ride. The first rule that matches counts, and a rule without categories matches every category of its operators. A run that no rule matches is dynamic. A category that sells a saver fare beside the full fare on the same train, such as SBB `IC`, is dynamic as well.

The class changes the estimate in three ways.

1. When the model has a live price of the same route, that price is the estimate of a fixed fare, as "Last price of a route" describes.
2. Only a fixed fare can have a length tariff as its prior, and only fixed fares have the distance curve with knots and the step per year.
3. Fixed and dynamic fares have separate noise, as "Noise and outliers" describes.

### Log price and distance

The model works with the logarithm of the price instead of the price itself, for three reasons. Fares grow by percentages rather than by euros, so a step in log price means the same for a cheap fare and a dear one. A log price can take any value and still turn back into a positive price. And the spread of fares around their typical value is about the same share at every distance. That last point matters, because the regression below assumes that the noise has one size.

How should the distance enter? The log of the distance is a natural first guess, but it would make a 1 km ride almost free. Real tariffs charge a base fee on top of a price per kilometre, so we shift the distance before we take the log:

$$
u = \log \frac{\text{km} + k_0}{\text{km}_\text{ref} + k_0},
$$

with a reference distance $\text{km}_\text{ref}$ of 100 km. To see why the shift $k_0$ stands in for a base fee, take a tariff of the form $\text{base} + \text{rate} \cdot \text{km}$. We can write it as $\text{rate} \cdot (\text{km} + \text{base}/\text{rate})$. With $k_0 = \text{base}/\text{rate}$, a log price of $a + u$ therefore reproduces the tariff exactly. The ČD fare of 17 crowns plus 2.04 per kilometre, for example, gives $k_0 = 8.3$. A slope on $u$ below 1 then makes the price grow more slowly over long distances, as national tariffs do.

Each country has its own $k_0$, and 14 km is the default. The model does not learn $k_0$, because it is the one parameter that does not enter linearly. Dividing by the reference distance makes every intercept the log price of a 100 km run. That keeps the intercepts and the slopes close to independent in the prior.

### Price levels

Without a length tariff, the log price of a run is a sum of terms:

$$
\begin{aligned}
\log p = {} & (a + b\,u + f\,v) && \text{global} \\
& + (a_c + b_c\,u + f_c\,v + q_c\,u^2) && \text{country } c \\
& + (o_\text{op} + e_\text{op}\,u + f_\text{op}\,v + q_\text{op}\,u^2) && \text{operator} \\
& + (a_k + b_k\,u) && \text{kind } k \\
& + d_{c,k} && \text{kind } k \text{ in country } c \\
& + g_{\text{op},\text{cat}} + h_{c,\text{cat}} && \text{category of the operator and of the country} \\
& + j_{r,k} && \text{kind } k \text{ in region } r \\
& + \textstyle\sum_i n_{\text{op},i}\,\phi_i + \sum_j y_{\text{op},j} && \text{knots and years of an operator with fixed fares} \\
& + (s\,v + t_\text{op}) \cdot \text{border} + \varepsilon.
\end{aligned}
$$

Each term is a feature times a weight. Together they form one linear regression $\log p = x^\top w + \varepsilon$, with a sparse feature vector of about twenty nonzero entries. The model leaves out any term whose prior spread in `data/fares/price_model.toml` is 0.

Why split the price this way? The split follows how prices differ across Europe. The level of prices differs a lot between countries, and a Polish train costs a fraction of a Swiss one over the same distance. How the price changes with the kind of train is much more alike. In most countries a high-speed train costs more than a regional one by a similar ratio. So the country terms carry the level, and the kind terms carry the shape that every country shares. Suppose the app has only seen regional prices in some country. It still gets a sensible high-speed price there, from the country's own level and the ratio between the kinds that other countries show. When the data of one country insist on a different ratio, the term $d_{c,k}$ lets that country depart from the shared one.

The operator terms do the same for an operator that prices unlike its country, such as OUIGO next to SNCF. An operator that sets its own fares usually differs in more than the level, so it also gets the shape of its own tariff. The slope $e_\text{op}$ is its price per kilometre. The term $f_\text{op}\,v$, with $v = 10 / (\text{km} + 5)$, is its base fare. To see why, compare the log price of $\text{base} + \text{rate} \cdot \text{km}$ with that of $\text{rate} \cdot \text{km}$. The first lies above the second by about $\text{base} / (\text{rate} \cdot \text{km})$, which falls off with one over the distance. The term $v$ follows that shape, from 1 at 5 km to 0.1 at 95 km. Finally, the curve $q_\text{op}\,u^2$ lets the tariff taper on long trips. These terms matter most in the Netherlands, where each regional operator has its own base fare and price per kilometre.

A fixed fare follows a tariff, and a tariff can bend at any distance. An operator with fixed fares therefore also has a distance curve of its own. The curve has 13 knots between 5 and 700 km, at equal steps on the log distance. A weight $n_{\text{op},i}$ is the offset at one knot, and the functions $\phi_i$ interpolate linearly between the knots. A price depends directly on the weights of the two nearest knots only, so a price of a 10 km trip says little about the bend of the curve at 200 km. For NS, the knots lower the mean error on unseen routes from 0.037 to 0.029 on the log price. NS publishes a price for each pair of stations and no table of prices per distance, so the prior of its fares is the price levels.

The years are the last terms of a fixed fare. The levels in `price_model.toml` are for the year `price_year`, and each later year adds one weight $y_{\text{op},j}$ to the log price. The steps add up, so a price of 2028 contains the steps of 2027 and 2028. After a rise of the tariff, the first prices of the new year move that step, and the prices of all distances rise with it.

The category term $g_{\text{op},\text{cat}}$ separates trains of one operator, such as `ICE` and `ICE Sprinter`. It is keyed by operator, because a category like `IC` means a different train in different countries.

What happens to an operator the model has no prices of? Its own terms sit at their prior, so the model has to borrow a shape from somewhere else. The base fare term $f_c\,v$ and the curve $q_c\,u^2$ of the country provide it, because they describe the tariffs of the country as a whole. The category term of the country, $h_{c,\text{cat}}$, does the same for the category. A Swiss `S` train of an operator without prices then costs what the `S` trains of SBB, BLS and SOB cost. The curve of the country matters most. Without it, the error on operators without prices is 0.313 on the log price instead of 0.226.

The border needs a term of its own. A fixed surcharge seems the obvious choice, but a short trip across a border costs about as much as a long one. The 19 km from Rzepin to Frankfurt (Oder) cost 17.50 euro, and the 23 km from Vallorbe to Frasne cost 29 euro. A fixed offset on the log price cannot fit that, because it scales the price instead of adding to it. The border surcharge is therefore a base fare $s\,v$ that fades with the distance, like the base fare of an operator. Each operator also gets an offset $t_\text{op}$, because each operator sells its international tickets by its own rules.

### Length tariffs

Many fixed fares depend only on a distance. On PolRegio, every trip of 21 to 25 km costs 11.80 złoty, and the price goes up at the next band. A smooth curve cannot give these steps. The `[[length_tariff]]` tables in `data/fares/tariffs.toml` therefore contain the published prices, each with its operators, its country, its categories, its source and the first day that it is valid. The file has these tables.

| Tariff | Year |
|---|---|
| The basic tariff of PolRegio and Koleje Wielkopolskie, which have the same table | 2026 |
| The basic fare of PKP Intercity on `TLK` and `IC` trains | 2026 |
| The domestic tariff of MÁV and GYSEV without `IC` trains, because their price includes a supplement | 2025 |

A table covers a run with a fixed fare when every ride is of one of its operators and categories and stays inside its country. A table without categories covers every category of its operators. Beyond its last band, a table gives the price of that band. The bands use the distance in whole kilometres.

For a covered run, the price $T$ in the table replaces the price levels as the prior. The model learns a correction to it:

$$
\log p = \log T(\text{km}) + r_\text{op} + \sum_i m_{\text{op},i}\,\phi_i + \sum_j z_{\text{op},j} + \varepsilon.
$$

Here $r_\text{op}$ is the level of the correction, and $m_{\text{op},i}$ are its offsets at the same knots as above. The weights $z_{\text{op},j}$ are the steps for the years after the year of the table. The correction is a factor on the price, so the bands stay where they are. The model trusts the table in its own year, and the level and the offsets have standard deviations of 0.5 and 0.2 percent. A step per year can move much more, because most tariffs change at a new year. A few prices after a change therefore correct the whole table. "Changes of a tariff" gives the numbers.

A live price of a covered run also updates the price levels. Operators without a table share the levels of the country and of the kind of train, so they learn from it.

The distance for the table is the length of the track along the stops of the train. The timetable bundle contains the length of the track between consecutive stops in the Netherlands and Poland. The builder measures it on the OpenStreetMap extracts in `rail_extract_urls` of `data/builder.toml`, as `docs/rail-geometry.md` describes. The planner adds two lengths to each ride. The first one is the sum of the track lengths along the stops of the train. The second one is the shortest route over all measured tracks between the two end stations.

The price levels use the shortest route, because NS prices fit it better. Prices of Koleje Wielkopolskie fit the track along the stops better, so the tables use that length. "Accuracy of the length tariffs" gives the numbers. In a run of several rides, the lengths of the rides are added up. For NS, the sum is too long when the station of a change is not on the shortest route.

A ride has no track length when the bundle has none for a pair of consecutive stops on it. This applies to all rides in Hungary. The model then uses the length of the line.

No length tariff can give a price that depends on more than the distance. Several Polish voivodeships have their own PolRegio tariffs, and PKP Intercity sells promotional fares below its table.

### Regional levels

In Italy and France, each region sets the fares of its regional trains. In Spain, the prices of the seed also differ per region. The price levels therefore contain an offset $j_{r,k}$ per region and kind of train, for runs inside one of the `region_countries` in `price_model.toml`. These are Italy, France and Spain. The model learns the offset from prices, and its prior mean is 0. A region without prices therefore has the level of its country.

The region of a run is the region of the boarding station of its longest ride, as a NUTS code. `data/fares/regions.geojson` contains the boundaries, from the NUTS 2021 file of GISCO at a scale of 1:20 million. The file has the French régions and the German states, which are NUTS 1 regions, and the Italian regioni and the Spanish comunidades autónomas, which are NUTS 2 regions. At this scale, a station on a coast or at a border can be outside every region. Its runs then have no regional offset.

The GISCO terms do not permit commercial use of the boundaries, and they require an acknowledgement of the source. The notice is "© EuroGeographics for the administrative boundaries", and the About pages of the app and of the viewer show it.

Germany is not in `region_countries`, because the offsets give no clear gain there. "Accuracy of the regional levels" gives the numbers. A stored live price whose rides have no `from_region` only updates the other terms.

### Priors

Every weight has a normal prior, independent of the others:

| Weight | Prior mean | Prior standard deviation |
|---|---|---|
| Global intercept $a$ | log price of 100 km at 0.11 euro per km | 0.05 |
| Global slope $b$ | 1 | 0.025 |
| Global base fare $f$ | 0 | 0.05 |
| Country intercept $a_c$ | the country's level from the file, else 0 | 0.35, or 0.1 for a published tariff |
| Country slope $b_c$ | 0, or -0.3 for Canada and the United States | 0.14, 0.1 for a published tariff, or 0.01 for Canada and the United States |
| Country base fare $f_c$ | 0 | 0.07 |
| Country curve $q_c$ | 0 | 0.14, or 0.01 for Canada and the United States |
| Operator $o_\text{op}$ | from the file, such as −0.4 for OUIGO, else 0 | 0.21 |
| Operator slope $e_\text{op}$ | 0 | 0.1, or 0.01 for Amtrak and VIA Rail |
| Operator base fare $f_\text{op}$ | 0 | 0.3 |
| Operator curve $q_\text{op}$ | 0 | 0.1, or 0.01 for Amtrak and VIA Rail |
| Kind intercept $a_k$ | from 0.3 for night to −0.3 for bus | 0.2 |
| Kind slope $b_k$ | 0 | 0.05 |
| Kind in a country $d_{c,k}$ | 0 | 0.2 |
| Category of the operator $g_{\text{op},\text{cat}}$ | 0 | 0.14 |
| Category of the country $h_{c,\text{cat}}$ | 0 | 0.4 |
| Kind in a region $j_{r,k}$ | 0 | 0.15 |
| Border base fare $s$ | 0 | 1.0 |
| Border offset of the operator $t_\text{op}$ | 0 | 0.42 |
| Knot of an operator with fixed fares $n_{\text{op},i}$ | 0 | 0.05 |
| Year of an operator with fixed fares $y_{\text{op},j}$ | 0 | 0.05 |
| Level of a length tariff $r_\text{op}$ | 0 | 0.005 |
| Knot of a length tariff $m_{\text{op},i}$ | 0 | 0.002 |
| Year of a length tariff $z_{\text{op},j}$ | 0 | 0.04 |

How should we read these numbers? A standard deviation of 0.2 on a log price lets a term move the price by about 20 percent before the data have to argue for more. The spreads of the price levels come from the tuning that "Tuning of the priors" describes. The spreads of the years and of the length tariffs are set by hand, because the seed has no prices from before and after a change of a tariff. The global terms have tight priors, because every price has a country and the country terms carry the level. The country levels come from the published tariff for Czechia, from the fare structure for the Netherlands and Belgium, and from rough figures elsewhere.

The priors also settle what the data alone cannot. A high country level with a low kind offset fits the same prices as a low level with a high offset, so the data cannot tell the two apart. The kind terms have a tighter prior than the country terms, and that puts the difference in the country.

Before any observation, the priors also set the width of the range, because a prediction adds up the variances of its terms. For a country without observations the range spans a factor of about 4 from low to high. That is wide, and it should be, given how little the model knows there.

### Bayesian linear regression

The model has to learn from one live price at a time, and it should know how sure it is of each weight. Bayesian linear regression does both. With a normal prior $w \sim \mathcal{N}(m_0, \Lambda_0^{-1})$, where $\Lambda_0$ is diagonal, and normal noise $\varepsilon \sim \mathcal{N}(0, \sigma^2)$, the posterior of the weights is normal too. We therefore only need its mean and its covariance.

The model keeps the posterior in two forms. The precision matrix $\Lambda$ and the information vector $h = \Lambda \mu$ are the exact state, and an observation $(x, y)$ adds to them:

$$
\Lambda \leftarrow \Lambda + \frac{x x^\top}{\sigma^2}, \qquad h \leftarrow h + \frac{x\,y}{\sigma^2}.
$$

A prediction needs the mean $\mu = \Lambda^{-1} h$ and the covariance $\Sigma = \Lambda^{-1}$. Solving for them after every observation would be slow, so the model keeps them beside $\Lambda$ and $h$ and updates them with the Sherman-Morrison formula. That costs $O(d^2)$ for $d$ weights:

$$
v = \Sigma x, \qquad
\mu \leftarrow \mu + \frac{y - x^\top \mu}{\sigma^2 + x^\top v}\, v, \qquad
\Sigma \leftarrow \Sigma - \frac{v v^\top}{\sigma^2 + x^\top v}.
$$

Without forgetting, this is recursive least squares with a prior. A prediction for a run with features $x$ has mean $x^\top \mu$ and variance $x^\top \Sigma x + \sigma^2$. The first part of the variance is the uncertainty of the weights, and the second is the spread of single fares. Both sums only run over the nonzero entries of $x$. The range is the mean plus and minus $z$ times the standard deviation, with $z = 1.28$ for 80 percent, taken back from the log. The median of the fare is $\exp(x^\top \mu)$. The middle of the range lies above the median, because the range is wider upwards in euros.

The timetable holds hundreds of categories, and most of them never get a live price. A row and a column in the matrices for each would waste memory, so a weight only enters the matrices when an observation first involves it. Until then the weight is at its prior and uncorrelated with the rest, and a prediction adds its prior mean and variance directly. When the weight does enter, its new row and column hold only its prior. That is exact, because no observation has linked it to anything yet. The matrices therefore grow with the operators, countries and categories the app has seen. The corrections of a length tariff share no weight with the price levels, but they are in the same matrices. The linear algebra uses `nalgebra`.

## The price table of the search

The planner's search prices millions of rides, and a full estimate for each would cost more than the rest of the search. The app therefore calculates price curves from the posterior mean of the model when it loads a bundle. There is one curve per class of ride. A class is the operator, the category, whether the trains have berths and the country of the boarding station.

`PriceTable` contains a row for each class, with the prior of the class and its corrections. A class that a length tariff covers has the prices of that tariff, and every other class has its price levels. The planner evaluates the row at every whole kilometre and stores the prices as a curve. The search then interpolates between two kilometres, so a step between two bands becomes a slope of one kilometre. The distance is the length of the track along the stops, or of the line where the bundle has no track length.

A curve is as long as the longest route of its class and the longest route of its operator together. Two rides in a row on one ticket always fit on it. A longer run has the last price of the curve.

The rows leave out the border surcharge, because the search prices a ride by the station it boards at. They also leave out the last prices of routes and the regional offsets, because a class has many routes and can be in several regions. Some prices in the search are therefore a little off. The ranking prices every journey the search returns with the exact cover, so the final order is still right.

The curves are a snapshot of the model. Prices the model learns later do not change them until the app loads a bundle again.

Each class also gets a pass row for the searches on pass days. The row says whether a pass covers the class, by the reservation rules of the ticket optimizer, and what a ride costs on top in whole cents. That is the middle of the seat reservation fee, or of the night accommodation fee for a class with berths. A seat reservation that is optional and not wanted costs nothing. The rule of the boarding station's country stands in for the whole ride, and the ranking again prices each pass option with the exact rules of the optimizer.

## Updates from live prices

### Observations

Each live price of a ticket for one adult in second class becomes an observation. The ticket's request already carries the run, with the operator, category, countries, distance and berths of each ride. The observation therefore needs nothing that the optimizer did not already know. Tickets for other travellers carry no run, because their fares follow rules the model does not know, such as youth fares.

The app stores observations in the table `price_observations` of its database. A row holds the stations, the local departure, the day of the lookup, the price in euro cents, the price as the site gave it, the name of the site and the rides as JSON. The table keeps the facts of the lookup and nothing derived from them, so a change of the kind table or of the terms simply reads the old rows anew. One route keeps one price per departure and day of lookup. A ticket looked up again, or a popular route looked up many times, then counts once per day and does not drown out the rest. The app deletes rows older than two years when it starts, because forgetting has made them count for almost nothing.

### Fare kinds

An observation also has a fare kind, which is fixed, saver or unknown. Some booking sites say which fare a price is, and the kind records this. The SBB site marks a fully flexible price as fixed and any other price as saver. A price of the ÖBB shop whose note names a Sparschiene is a saver fare. Koleo and NS sell normal fares, so their prices are fixed. The other sites, such as those of DB, Trenitalia and DSB, give no kind, so their prices are unknown. The column `fare_kind` of `price_observations` holds the kind, and older rows have the kind unknown.

A saver price of a fixed category is not the fixed fare. The model learns from it as from a dynamic fare, so it does not become the last price of its route and does not change the noise of fixed fares. A fixed price of a dynamic category gets no special treatment, because the estimate of a dynamic category is the lowest fare that the site shows.

### Decay of old observations

Prices change with the yearly tariff and with demand, so an old observation should count less than a new one. Before the model learns from an observation of a later day, it moves the posterior towards the prior:

$$
\Lambda \leftarrow \lambda \Lambda + (1 - \lambda) \Lambda_0, \qquad
h \leftarrow \lambda h + (1 - \lambda) \Lambda_0 m_0, \qquad
\lambda = 2^{-\Delta / 182},
$$

where $\Delta$ is the number of days since the last observation. Data therefore lose half their weight in half a year.

The decay follows days, not observations. If it followed observations, a busy operator would age the data of a rare one. The decay also moves towards the prior instead of only scaling the precision down. Plain scaling would let the variance of a weight that nobody observes grow without bound, while moving towards the prior keeps it at its prior variance. The decay adds a term of full rank, so the model then inverts $\Lambda$ again to compute the mean and the covariance. It splits the matrix into blocks and inverts it with Schur complements, down to blocks of 48 weights that it inverts with a Cholesky factorization. That also clears the rounding errors that the rank-one updates collect. All of this happens once per day with observations, not once per observation.

### Noise and outliers

The noise $\sigma^2$ says how far single fares scatter around the model, and it differs a lot between countries and operators. Dutch fares lie within a few percent of the tariff. Swiss fares scatter by a third, through zone fares and saver fares. One noise for all would make the Dutch ranges too wide and the Swiss ones too narrow. A separate noise for every operator has the opposite problem, because it is a poor estimate for an operator with few prices.

Fixed and dynamic fares have separate noise at every level, because fixed fares scatter much less than dynamic fares of the same operator. For a run that a length tariff covers, the residual is the difference between the log of the live price and the log of the corrected price of the tariff.

The model takes the middle road with three levels of noise, and each level shrinks towards the one above it. The top level is the noise of a kind of train in every country. It starts at a standard deviation of 0.3 on the log price, which counts as 20 observations, and becomes the mean of that prior and the squared residuals. The middle level is the noise of a kind of train in one country, which starts from the noise of the kind and counts it as 10 observations. The bottom level is the noise of an operator, which starts from the noise of its kind of train in its country, also with a weight of 10. A prediction uses the noise of its operator. An operator with few prices therefore gets about the noise of its country, and an operator with many prices gets its own. With these levels, 81 percent of the prices on unseen routes fall inside the range. With the noise of a kind of train in one country alone, 86 percent do, so those ranges are wider than they need to be.

Which residual should the noise learn from? The residual before the update still carries the error of a prior that the data have since corrected, and it would keep the noise high long after the model has learned. Each level therefore learns from the residual after the update, $y - x^\top \mu$ with the new mean. That residual errs the other way, because the weights have just moved towards the observation. They took up a share of it equal to its leverage $x^\top \Sigma x / \sigma^2$, so the model divides the squared residual by one minus the leverage. The noise decays with the same factor as the weights.

A booking site sometimes returns a price that is no fare, such as a promotion of one euro or a price for part of the trip. One such price should not drag the model far. An observation more than 2.1 standard deviations from the prediction therefore counts as if its noise were large enough to put it at 2.1, and it moves the model by a bounded amount. The model ignores prices below 50 cents, because their logarithm says nothing about a fare.

The corrections of a length tariff treat such a price in another way. Many live prices of PolRegio and PKP Intercity are from another fare, such as the tariff of a voivodeship or a promotion. Those prices say nothing about the table, however many there are. The model therefore uses a mixture of two normal distributions. A live price is at the corrected tariff, with a standard deviation of 0.02, or it is from another fare, with a standard deviation of 0.5. Before the model sees the price, the first case has a probability of 0.7. The residual then gives the probability that the price is at the tariff, and the update multiplies the information of the price by it. A price that is far from the tariff changes the corrections by almost nothing. It still counts for the noise, so an operator with many other fares has a wider range.

### Runs that share trains

Two runs on the same day that ride some of the same trains have fares that move together, because the site prices them from the same trains and the same day. A live price for one run therefore says something about the other, beyond what the regression learns about the terms.

The model keeps the last live runs of each day in memory, with the train, the distance and the residual of every ride. When it predicts a run, it compares the run with each kept run of the same day. The shared part $c$ is the sum of $k_A k_B$ over the trains that both runs ride, divided by $K_A K_B$, where $k$ is the distance of one ride and $K$ the distance of the run. Two identical runs give $c = 1$ and runs without a common train give $c = 0$. The covariance of the two fares around the model is

$$
\operatorname{cov} = c \, \kappa \, \sqrt{\sigma_A^2 \sigma_B^2},
$$

where $\kappa$ is `common_share` in `price_model.toml`, set by hand to 0.9. The model then does the conditional update of a Gaussian. The gain is $\operatorname{cov} / (\sigma_A^2 + v_A)$, with $v_A$ the variance of the weights at the kept run. The mean of the new run moves by the gain times the residual of the kept run, and its noise variance shrinks by the gain times the covariance. Because $\kappa < 1$, the noise never reaches zero, so a second run on the same trains still gets a range.

Runs of another day or without a common train change nothing. A later price for the same trains and day replaces the earlier one. The model keeps at most `kept_runs` runs and forgets the runs whose day has passed. The price note names the trains that the estimate leans on.

### Last price of a route

A fixed fare has the same price on every lookup of the same route in the same direction, until the tariff changes. The model therefore keeps the last live price of each route with a fixed fare. The key of a route is the operator of the longest ride and the names of the two end stations, in either direction. When a run with a fixed fare has such a price, that price is the median of its estimate. The range follows from a standard deviation of 0.02 on the log price (`[route]` in `price_model.toml`), which leaves room for a small change of the tariff. Such a run does not use the runs that share its trains, because the price of its own route says more.

### Start of the app

The app does not store the posterior. At start, it builds the posterior from three sources in order.

1. The priors in `data/fares/price_model.toml`.
2. The seed observations in `data/fares/price_seed.jsonl`, compiled into the app.
3. The rows of `price_observations`, in the order of their lookup.

Each source goes through the same update as a live price. A change of the priors, the kind table or the terms therefore needs no migration, because the next start learns everything again under the new layout. The model then decays to the current day.

A live price also changes the estimate of its own ticket. The app therefore keeps the estimate from before the first live price of a ticket. The Tickets screen shows that estimate as "Estimate was" next to the live price.

The web app learns only from the priors and the seed observations. For the same trip, its estimate can differ from the estimate of a desktop app that has learned from live prices.

## The seed

A new install has no live prices of its own. The seed gives the model observations for the countries the app has live prices for, before the traveller has looked anything up. It also gives a few published fares of Amtrak, which has no live prices in the app. The seed run is a mode of the app. With `BTT_PRICE_SEED_OUT` set to a file, the app picks rides across the timetable bundle, prices each through the same live lookups as the Tickets screen, writes every price as a line of JSON and exits. `BTT_PRICE_SEED_RIDES` sets the number of rides per operator, `BTT_PRICE_SEED_OPERATORS` the operators, `BTT_PRICE_SEED_DAYS` the days ahead of the departures and `BTT_PRICE_SEED_RANDOM` the seed of the random choice. `BTT_PRICE_SEED_DESIGN` sets how the run picks the rides.

| Design | Rides |
|---|---|
| `stop-patterns` | A random stop pattern and then one of its trips, from a random stop to a later stop. This is the default. |
| `trips` | A random trip, so a line with more trains gets more rides. |
| `station-pairs` | Routes with different end stations, with one ride each. |
| `neighbouring-stations` | Routes between two stations that follow each other on a trip, with one ride each. |
| `fare-audit` | Four rides per route, to test whether its fare is fixed. `BTT_PRICE_SEED_RIDES` then sets the number of routes. |

`BTT_PRICE_SEED_SITES` limits the run to the booking sites that it names, such as `NS fares`. A cross-border train can lead to the booking site of another operator than the one that `BTT_PRICE_SEED_OPERATORS` names. Set this variable when the terms of some sites forbid automated lookups.

The rides are single trains of the operators that a booking site with live prices sells. Each ride departs 3, 10, 21 or 40 days after the run, unless set otherwise. The random generator has a fixed seed by default, so the same bundle gives the same rides and another seed gives other rides. The operators take turns, because a site that fails once refuses requests for fifteen minutes. A ride whose site is paused waits for it and is tried up to three times, and meanwhile the other operators go on. The run leaves the app database alone, so the seed and the traveller's own prices stay apart. It runs by hand, outside the build of the timetable, because live prices change between runs and the build has to be reproducible. After a change of tariffs it is enough to run it again.

The seed in the repository holds 1552 prices of 33 operators. Nearly all of the first 1198 were looked up on 8 October 2026, in runs over all operators and in runs for the Netherlands, Switzerland, Poland and the operators with mostly fixed fares. The next 176 were looked up on 28 November 2026, for regional trains of MÁV, DB Regio, Trenitalia, Renfe and SNCF. Another 171 are NS prices that were looked up on 23 December 2026. The Dutch and Polish prices also contain the two track lengths of the ride, if the timetable has them. Austria and Italo have almost nothing, because their booking sites failed during the runs.

The other 7 are Amtrak fares that other websites published, and the `source` field of each one names the page. The terms of the Amtrak website forbid the retrieval of data from it, so the app has no live lookup for Amtrak and the seed run does not price its trains. The Acela has no coach class, so its fares are for business class.

| Page | Fares | Kind of fare | Departure time |
|---|---|---|---|
| seat61.com | 4 | Lowest published fare | Placeholder |
| ourbus.com | 2 | One comparison of two trains | Placeholder |
| bookishwayfarer.com | 1 | Fare that a traveller paid | Known |

A placeholder departure time is 12:00 on the day of the lookup. The fare on most days is above the lowest published fare of a route, so the 4 rows from seat61.com lower the estimates of Amtrak trains. The fares all cover New York to Boston or Washington, and estimates of other Amtrak routes rest mostly on the priors and on European prices.

`cargo run -p btt-fares --example price_seed_report` checks a seed file. It holds out every fifth observation, learns from the rest and reports the median error of the prediction and the share of held-out prices inside the range. It reports these per country and per kind, next to the same numbers for the model at its prior.

### Tuning of the priors

The priors above have about twenty spreads, and setting them by hand is guesswork. We tune them on the seed instead, with `cargo run --release -p btt-fares --example price_tuning -- <prices.jsonl> [mode]`. The example scores the model as the app runs it. It splits the prices into five folds, lets the model learn online from four of them and predicts the fifth. It repeats this over three different splits, which makes the scores less noisy.

How the prices are split into folds decides what the score measures. With folds by route, a route is in one fold only, in both directions, so the score says how well the model prices a route it has not seen. That is the common case in the app, but not the only one. With folds by operator, the test part holds operators that the training part has no price of. With folds by country, it holds countries without prices. These two say how well the model borrows from the rest when it has nothing of its own.

The example has a few modes. The mode `variants` compares the shipped priors with versions that leave out one group of terms. The mode `tune` changes one spread at a time and keeps a change when it lowers the objective. The objective is the mean error of the folds by route plus half the mean error of the folds by operator. The mode `tune-density` then tunes the noise on the mean negative log density, a score that rewards a range that is narrow and still holds the price. The mode `fare-rise` measures how the model learns a change of the tariffs, as "Changes of a tariff" describes.

Why does the objective include the folds by operator? A tuning on the folds by route alone lets the spreads grow wide and drops the kind terms. On the first 1198 prices of the seed, that lowers the error on unseen routes, but it raises the error on unseen operators from 0.344 to 0.399, with ranges that hold all their prices. The model then fits the operators it knows at the cost of the ones it does not. For the same reason the kind terms stay in, although the tuning drops them. Without them, a high-speed train in a country without prices is off by 0.553 instead of 0.470.

The table below compares the shipped priors with a reference model on the 1545 live prices of the seed. The reference has the same length tariffs and the same regional levels, but hand-set spreads. It leaves out the global and the country base fare, the curve and the category of the country, the knots and the years of an operator, and the border base fare and offset of the operator. It has a fixed border surcharge instead, and the noise of a kind of train in one country only. The error is the mean absolute error of the log price, and the range is the share of prices inside it.

| Folds | Median error, reference | Median error, shipped | Error, reference | Error, shipped | Range, reference | Range, shipped |
|---|---|---|---|---|---|---|
| By route | 1.087 | 1.072 | 0.177 | 0.166 | 86 percent | 82 percent |
| By route, three other splits | 1.087 | 1.073 | 0.177 | 0.166 | 87 percent | 81 percent |
| By operator | 1.263 | 1.126 | 0.310 | 0.226 | 88 percent | 94 percent |
| By country | 1.386 | 1.243 | 0.384 | 0.301 | 92 percent | 95 percent |

On unseen routes the error drops by 6 percent, and the range comes down to 82 percent, close to its target of 80. On unseen operators the error drops by 27 percent, and on unseen countries by 22 percent. The three other splits never took part in the tuning, and they show the same gain, so the tuning has not just fitted the splits it saw.

Which terms earn their place? The next table leaves out one group of terms from the shipped priors at a time and shows the error on unseen routes and on unseen operators.

| Without | Routes | Operators |
|---|---|---|
| Nothing | 0.166 | 0.226 |
| The base fare of the country and the global one | 0.166 | 0.230 |
| The curve of the country | 0.167 | 0.313 |
| The category of the country | 0.170 | 0.245 |
| The regional levels | 0.171 | 0.226 |
| The knots of the operators with fixed fares | 0.168 | 0.227 |
| The corrections of a length tariff in its own year | 0.166 | 0.226 |
| The border base fare and operator, with a fixed surcharge instead | 0.168 | 0.223 |
| The noise of the kind and of the operator | 0.168, with 87 percent in the range | 0.225 |

The curve of the country matters most for unseen operators, and the regional levels and the category of the country matter most for unseen routes. The base fares barely move either score, but they cost little. The corrections of a length tariff in its own year change nothing here, because the live prices at the tariff match the published tables. They are there for a table with an error.

The weak spot is the range for an unseen operator, which holds 94 percent of the prices where it aims for 80. The prior spreads of the operator terms set that width. Narrower spreads would narrow the range, but they would also pull the estimates for operators with prices towards their country. The tuning prefers the better estimate.

### Accuracy

The experiments in this section and in "Other kinds of model" use the reference model of the previous section, without the regional levels. The numbers are those of the reference, but the conclusions about which inputs help hold for the shipped model too.

`cargo run -p btt-fares --example price_experiments -- <prices.jsonl>` compares sets of terms by cross-validation in five folds by route. This example counts the two directions of a route as two routes, so its errors are lower than those on a route that is new in both directions. The error is the factor between the estimate and the live price. The median error is the factor that half the prices stay within, so a median error of 1.1 means that half the estimates lie within 10 percent of the price. The model learns online in each fold, as in the app.

| Prices | Count | Median error | Prices inside the range |
|---|---|---|---|
| The Netherlands, NS and six regional operators | 411 | 1.043 | 94 percent |
| Poland, PKP Intercity and four regional operators through Koleo | 187 | 1.111 | 86 percent |
| Switzerland, SBB, BLS, SOB and RhB | 231 | 1.200 | 84 percent |
| Italy, Trenitalia | 72 | 1.199 | 82 percent |
| Denmark, DSB | 36 | 1.442 | 72 percent |
| All operators, one run | 258 | 1.291 | 79 percent |

Dutch and Polish fares follow published tariffs, and the model learns them to within a few percent. The terms for the base fare and the price per kilometre of each operator matter most there, because each regional operator sets its own. Why does the Dutch range of this table hold 94 percent instead of 80? Most Dutch prices hit the tariff almost exactly, and a few lie well off it. A normal range that is wide enough for the few then holds more than 80 percent of the rest.

Italian regional fares are set by each region. A short trip in Lazio costs about one euro, and the Cinque Terre line has a tourist fare of eight euro. The model learns an offset for each region and kind of train, but not the fare of a single line. Danish saver fares vary a lot from train to train.

Swiss fares are harder to explain. We tried the days ahead, the time of day, the weekend, a curve in the distance, a shift of 0, 5 or 20 km, hinges in the distance curve at 5, 15 and 40 km, and an offset per station or per region of about 25 km. None of them moves the error by more than the noise. All land between 1.19 and 1.24, with mean errors of the log price between 0.238 and 0.262. A fit on all prices leaves a spread of about 0.3 on the log price within every group of distance, days ahead, hour, category and operator. The error therefore comes from what the model does not see. Short Swiss trips cost the fare of the zones of a local tariff network, which does not follow the distance. And a saver fare can halve the price of a train when the site has one left.

Saver fares suggest that the time of day should matter, so we tested it on the first 1198 prices of the seed. A band of the day and a weekend term for every train leave the median error at 1.146, against 1.138 without them. The same terms for each operator give 1.149, for each kind of train 1.143, and for both together 1.146. The mean error of the log price goes from 0.217 to between 0.219 and 0.223, so the terms add noise and no signal. The residuals of the regression have a mean between -0.07 and 0.06 in every band of three hours, against a spread of 0.21 to 0.33 within the band. Night trains all leave in the evening, so the time of day cannot separate them.

The days ahead are the other obvious candidate. A saver fare opens and closes at a step and not along a curve, so we test them in bands of 0 to 2, 3 to 7, 8 to 14, 15 to 29 and 30 or more days. The seed holds 30 different days ahead from 1 to 77, with at least 165 prices in every band. The bands for all trains give a mean error of 0.218, against 0.217 without them. The bands for each operator give 0.214 and a median error of 1.137 against 1.138, and a smooth term for each operator gives 0.215. The bands for each country give 0.217. The best of them lowers the mean error by 1.4 percent, which is within the noise of five folds. In this data, a day train therefore gets no use from the days ahead.

### Accuracy of fixed fares

`price_tuning` with the mode `groups` reports the scores per country, kind, operator and pricing class. Its column `width` is the mean width of the range on the log scale. Its column `narrow` is the share of ranges that the app shows as one amount, such as `~€10`. A range is narrow when its width in euros is at most 6 percent of its low end, with a minimum of 0.20 euro and a maximum of 4 euro. `BTT_FOLD_BY=route` puts each route in one fold only. `BTT_FOLD_BY=repeated` tests the latest lookup of each route that the seed has more than once, after the model has learned from all other prices.

The first table compares the model with and without the pricing classes and what depends on them. Without the classes, the price levels are the prior of every run, and no fare has knots, years or a last price of its route. Folds by route test each of the 1545 prices three times, in three random splits.

| Prices | Folds | Count | Median error, without | Median error, with | Inside, without | Inside, with | Width, without | Width, with |
|---|---|---|---|---|---|---|---|---|
| All | By route | 4635 | 1.086 | 1.072 | 82 percent | 82 percent | 0.544 | 0.510 |
| Fixed | By route | 3858 | 1.066 | 1.049 | 84 percent | 82 percent | 0.443 | 0.385 |
| Dynamic | By route | 777 | 1.336 | 1.328 | 74 percent | 78 percent | 1.044 | 1.127 |
| Fixed | Repeated routes | 82 | 1.034 | 1.000 | 90 percent | 99 percent | 0.301 | 0.075 |
| Dynamic | Repeated routes | 7 | 1.510 | 1.446 | 43 percent | 57 percent | 1.019 | 1.131 |

On a route that the model has a live price of, a fixed fare shows as one amount in 95 percent of the tests. On any other route the range of a fixed fare is 13 percent narrower than without the classes, and none of these ranges is narrow enough for one amount.

The next table shows the same comparison for some countries and operators, with folds by route.

| Prices by route | Median error, without | Median error, with | Width, without | Width, with |
|---|---|---|---|---|
| The Netherlands | 1.030 | 1.023 | 0.227 | 0.214 |
| NS | 1.024 | 1.015 | 0.209 | 0.194 |
| Poland | 1.110 | 1.056 | 0.546 | 0.488 |
| Koleje Wielkopolskie | 1.048 | 1.001 | 0.270 | 0.200 |
| PolRegio | 1.115 | 1.003 | 0.415 | 0.378 |
| Hungary | 1.223 | 1.188 | 1.058 | 0.730 |
| Italy | 1.145 | 1.137 | 0.717 | 0.652 |
| Spain | 1.125 | 1.115 | 0.623 | 0.506 |
| France | 1.203 | 1.208 | 0.778 | 0.798 |

The length tariffs give the gain in Poland and Hungary, and the knots give the gain for NS. In Hungary, the mean error of the log price rises from 0.316 to 0.333 with the table of MÁV, because a few live prices of MÁV are far below the published tariff.

### Accuracy of the regional levels

The table compares the model with and without the regional levels, with folds by route. Each price is on a route that the model has not learned from. The error is the mean absolute error of the log price.

| Prices by route | Median error, without | Median error, with | Error, without | Error, with | Inside, without | Inside, with | Width, without | Width, with |
|---|---|---|---|---|---|---|---|---|
| All | 1.077 | 1.072 | 0.171 | 0.166 | 81 percent | 82 percent | 0.517 | 0.510 |
| Italy | 1.213 | 1.137 | 0.231 | 0.183 | 81 percent | 84 percent | 0.743 | 0.652 |
| Spain | 1.145 | 1.115 | 0.171 | 0.150 | 74 percent | 82 percent | 0.542 | 0.506 |
| France | 1.206 | 1.208 | 0.304 | 0.302 | 75 percent | 75 percent | 0.727 | 0.798 |

The gain is in Italy and Spain. In France, the errors stay almost the same and the range becomes 10 percent wider.

With Germany in `region_countries`, the median error of the German prices rises from 1.251 to 1.272, and their mean error falls from 0.306 to 0.300. Their range becomes 6 percent wider. The seed has 35 German prices, so these differences depend on a few prices.

### Accuracy of the length tariffs

The table compares the three possible lengths of a ride for the operators whose rides have a track length. Each price is on a route that the model has not learned from, in folds by route. The first rows are operators whose prior is a length tariff, and the other rows are operators whose prior is the price levels. An exact price is within 1 percent of the live price.

| Prices | Prior | Exact, line | Exact, track along the stops | Exact, shortest track |
|---|---|---|---|---|
| Koleje Wielkopolskie | Tariff | 82 percent | 92 percent | |
| PolRegio | Tariff | 42 percent | 52 percent | |
| PKP Intercity | Tariff | 9 percent | 17 percent | |
| NS | Price levels | 27 percent | 28 percent | 35 percent |
| Six Dutch regional operators | Price levels | 14 percent | 19 percent | 19 percent |

The track length does not correct the prices that depend on more than the distance. Most of the other prices of PolRegio are from regional tariffs, and most of the other prices of PKP Intercity are promotional fares.

A comparison of the table of Koleje Wielkopolskie with 109 live prices, without the model, shows why the tables use the track along the stops. With that length, 98 percent of the prices are equal to the table, and with the shortest track 94 percent.

### Changes of a tariff

`price_tuning` with the mode `fare-rise` measures how many prices the model needs after a change of the tariffs. The model first learns from four folds of the seed. Then a new year starts in which every fixed fare is 6 percent higher, and the model learns from 0, 3, 10 or 30 of the new prices of each operator. The table shows the mean error of the log price on the fifth fold with the higher prices. The last column is the error without a rise and without new prices.

| Operator | Prior | 0 prices | 3 prices | 10 prices | 30 prices | No rise |
|---|---|---|---|---|---|---|
| Koleje Wielkopolskie | Tariff | 0.067 | 0.019 | 0.016 | 0.015 | 0.015 |
| PolRegio | Tariff | 0.137 | 0.133 | 0.128 | 0.126 | 0.123 |
| MÁV | Tariff for 17 of 46 prices | 0.357 | 0.352 | 0.340 | 0.335 | 0.333 |
| NS | Price levels | 0.065 | 0.031 | 0.029 | 0.028 | 0.027 |
| Arriva on Blauwnet | Price levels | 0.059 | 0.030 | 0.027 | 0.026 | 0.023 |
| Keolis on RRReis | Price levels | 0.057 | 0.028 | 0.027 | 0.022 | 0.025 |

Three prices are enough for most of the correction when the prices of an operator are close to its tariff. PolRegio and MÁV need more. Their tables cover 48 and 17 prices of the seed, and only about half of these are within 1 percent of the table. A price from another fare says little about the change of the tariff. The test only covers a rise by the same percentage at every distance. A tariff that changes its shape needs prices at many distances.

### Exact share of fixed fares

A fixed fare follows from a tariff, so an estimate is right or wrong and the median error says little about it. `cargo run --release -p btt-fares --example fixed_fare_models -- <prices.jsonl> [pairs.csv]` therefore reports the share of fixed fares that a model predicts exactly, which means within 1 percent or 1 cent. It compares the shipped model with two simpler ones. The first takes the price of the ride of the same operator with the nearest distance. The second fits a step function of the distance per operator.

The table shows the result on the 1286 fixed fares of the seed. With folds by route, both directions of a route are in the same fold. With folds by station, no training price starts or ends at a station of the tested route.

| Model | Exact, by route | Within 5 percent, by route | Exact, by station | Within 5 percent, by station |
|---|---|---|---|---|
| Shipped | 20 percent | 51 percent | 18 percent | 47 percent |
| Nearest price | 25 percent | 38 percent | 24 percent | 37 percent |
| Distance steps | 27 percent | 40 percent | 25 percent | 38 percent |

Half of the training prices already give the two simpler models an exact share of 23 percent by route. More prices of random routes therefore add little to these models. No model comes near an exact share that would replace a table of prices.

A table with the price of every route needs one lookup per station pair and direction. `cargo run --release -p btt-planner --example station_pair_counts -- <bundle>` counts the pairs that each operator connects without a change, and writes the file `pairs.csv` that `fixed_fare_models` reads.

### Audit of fixed fares

`cargo run -p btt-fares --example fare_audit -- <prices.jsonl>` checks the pricing rules on prices from the design `fare-audit`. For each operator, it reports how many routes have the same price on two travel days, at two times of day and in both directions.

The audit of 22 December 2026 asked the NS site for the fares of `ns`, `arriva`, `blauwnet`, `rrreis` and `r-net`. All routes had the same price 14 and 42 days ahead. The two directions had different prices on 8 of 164 routes, all of Arriva and Blauwnet. The difference was at most 1.2 percent on six of these routes, and 15 and 30 percent on the other two. The site asks for a day and not for a time, so the audit does not show whether these fares depend on the time of day.

A second run compared 24 December 2026 with 2 February 2027 on 28 routes. The four routes of `ns` kept their price. Most routes of the other four operators cost 4 to 6 percent more in 2027. The seed prices of these operators are from before that change.

### Other kinds of model

Perhaps the regression is too stiff, and a more flexible learner would find structure that it misses. `cargo run --release -p btt-fares --example price_model_families -- <prices.jsonl>` tests this. It compares the regression with learners that read more inputs than it does, on the first 1198 prices of the seed in five folds by route. The two directions of a route count as two routes here as well. The regression is fitted in one batch with the terms of the model. The other models learn from its residuals. Those residuals come from an inner cross-validation, so that they are as large as the residuals on unseen prices.

| Model | Median error | Mean error of the log price |
|---|---|---|
| Regression of the model | 1.129 | 0.203 |
| Regression and boosted trees of depth 2 | 1.124 | 0.198 |
| Regression and boosted trees of depth 4 | 1.122 | 0.200 |
| Regression and boosted trees of depth 6 | 1.128 | 0.205 |
| Regression and a Gaussian process | 1.133 | 0.203 |
| Regression and the average of the process and the trees | 1.121 | 0.198 |
| Boosted trees alone | 1.129 | 0.218 |

The trees read the distance, the country, the operator, the kind, the category, the days ahead, the hour, the weekday, the border and the estimate of the regression. The process reads the same numbers, with the operator and the country as one-hot columns. None of them beats the regression by more than 2.5 percent on the mean error, and the trees alone are only 7 percent worse. With these inputs the regression leaves about as much error as any of the learners. A better model would need an input that the seed does not record, such as how many saver fares a train has left.

The same example also tests the range. The range is the low and the high price that the app shows for an estimate, and it aims to hold 80 percent of the live prices. Could ranges from the residuals of the regression do better than the posterior? The shipped range holds 82 percent of the prices at a mean width of 0.543 on the log scale. The 10th and the 90th percentile of the residuals, scaled by the spread of the operator, hold 80 percent at a width of 0.572. Here the spread of an operator shrinks towards the spread of all prices by the number of prices that the operator has. The shipped range is therefore narrower at about the same coverage.

The ranges from residuals also fail for an operator without prices. With every operator in one fold only, the test part holds operators that the training part has no price of. The ranges from residuals then hold 50 percent of the prices, because they know no spread for the operator. The shipped range holds 93 percent at a width of 1.527. The posterior, scaled by the quantiles of the standardized residuals, holds 81 percent at a width of 1.136. A normal range that is cut from 93 to 81 percent would be about 1.1 wide, so the scaled posterior gains nothing. The shipped range therefore stays.

## Cost

A prediction is a few hash lookups and about a hundred multiplications over the nonzero entries of the feature vector. An observation costs one rank-one update of the $d \times d$ covariance, or two for a run that a length tariff covers. A day with observations costs one inversion of $\Lambda$. After the seed the model has 818 weights, and its two matrices take 10.7 megabytes. In a release build, the start of the model with the 1545 prices of the seed takes about 0.6 seconds, and the inversion takes about 60 milliseconds. An observation takes 0.3 to 0.5 milliseconds, or 5 to 8 milliseconds when it adds weights. The price book shares the model with the code that feeds it, behind a read-write lock, so planning tickets and learning from a lookup do not wait on each other for long.

## Limitations

### Fares the model does not separate

The model predicts one fare per run, the lowest a site shows. Saver fares depend on how far ahead the ticket is bought, on the time of day and on the weekday, and a site shows the saver fare when it has one. The observations keep the departure and the day of the lookup, but no term uses them, so the noise of the dynamic operators absorbs that spread. A price for the next day and one bought a month before fall into the same range.

A site that shows a saver fare beside the full fare gives one observation per lookup, and that is the lowest fare. The table `price_observations` keeps one price per route, departure and day of lookup, so the full fare is not stored beside the saver fare. A dynamic category therefore learns no fixed fare of its own, even where the site shows it.

Most sites give no fare kind. A saver price from the DB, Trenitalia or DSB site in a fixed category therefore counts as a fixed fare and becomes the last price of its route.

### Pricing rules

The pricing rules are set by hand from the categories of the seed and the fare rules of each operator. A category that the rules do not name gets the dynamic class, so a fixed fare of such a category has a wider range than it needs.

### Prices of routes

The last price of a route does not expire. After a change of the tariff, the estimate stays at the old price until the app looks up the route again. The steps per year do not correct it, although they correct the estimates of all other routes of the operator. The key uses the names of the end stations. Two stations with the same name can therefore share a price, and a station with two names in the timetable has two prices. The key also leaves out the path, so two paths with different fares between the same stations share one price. The same holds for the two directions of a route, although some tariffs give them different prices. "Audit of fixed fares" shows how often that happens in the Netherlands.

### Year of a fare

The step per year follows the day of the lookup and not the day of travel. A price that the app looks up in December for a trip in January therefore counts for the old year, although some sites already show the new fare. A tariff that changes in the middle of a year has no step of its own. Its new prices then change the step of that year or the other terms, together with the old prices of the year.

### Night trains

A Nightjet or a EuroNight does not follow the distance. Its cheapest seat costs 25 to 50 euro whether the route is 500 or 1200 kilometres long. The general model prices a night train by its distance like a day train, and it was off by a median factor of 3.7. A run in which one of these trains is the longest ride is therefore priced from the offers of the ÖBB shop, and so is the accommodation of a night ride. `docs/night-train-fares.md` describes that fit. Night trains that the shop does not sell, such as the Intercités de nuit, still use the general model.

### Runs with several operators

A run takes the operator and category of its longest ride and the kind of its fastest. A ticket that covers a regional train of one operator and a long-distance train of another is therefore priced as the long-distance operator's train over the whole distance. Through tickets mostly work that way. A site that sells the two rides separately within one ticket can come out higher.

### Fixed shift

The shift $k_0$ is set by hand per country, from a tariff where one is known and 14 km elsewhere. A country whose base fee differs much from that gets short rides that are too cheap or too dear. The base fare terms of the country and of each operator make up for most of it once they have observations, and the country slope makes up for some of the rest.

### Width of the range

Unless the last price of a route sets it, the range comes from a normal distribution of the log price. Saver fares give fare distributions with a long tail towards cheap prices, which a symmetric range in log space does not follow. The optimizer decides with the middle of the range, which lies above the median and rises with the uncertainty. A long run with an uncertain prediction can therefore look dearer than two shorter runs, and the optimizer then splits a ticket that one ticket would cover. In countries with fixed tariffs the opposite happens. Most prices hit the tariff and a few lie well off it, so the range holds more than its share.

### Shared trains

The value of `common_share` is a guess and no fit. The model also treats the residual of a kept run as exact, and it learns nothing from runs of past days, since the fares of another day are not the same fares.

### Prior levels

Outside the countries with a published tariff, the country levels in the prior are rough. The seed covers only the countries that a booking site with live prices sells. Belgium, Slovakia and the Baltic states therefore stay at their prior until a lookup or a published tariff covers them. The levels and slopes of Canada and the United States are rough guesses too. In the United States, only the 7 published Amtrak fares of "The seed" correct them, and Canada has no fare data. These guesses price VIA Rail, Brightline, most Amtrak routes and the commuter railways without published fares.

## References

- C. M. Bishop. Pattern Recognition and Machine Learning, chapter 3. Springer, 2006. Bayesian linear regression with a normal prior.
- S. Haykin. Adaptive Filter Theory, 4th edition. Prentice Hall, 2002. Recursive least squares with exponential forgetting.
- J. Sherman, W. J. Morrison. Adjustment of an Inverse Matrix Corresponding to a Change in One Element of a Given Matrix. Annals of Mathematical Statistics 21(1), 1950.
- R. Kulhavý, M. B. Zarrop. On a General Concept of Forgetting. International Journal of Control 58(4), 1993. Forgetting towards a prior instead of plain exponential forgetting.
- P. J. Acklam. An algorithm for computing the inverse normal cumulative distribution function, 2003. The quantile for the width of the range.
