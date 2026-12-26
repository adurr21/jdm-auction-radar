# Test fixtures

Saved copies of real pages from the sites, trimmed to the parts the adapters
read. The adapter tests in `src/sources/*.rs` run against these files, so every
test in this project runs offline and never touches a site.

| File | Where it came from | What it keeps |
| --- | --- | --- |
| `car_sensor/supra_newest.html` | `carsensor.net/usedcar/bTO/s086/index.html?SORT=19` | The description tag with the result count and the first three listings |
| `car_sensor/toyota_series.html` | `carsensor.net/usedcar/shashu/bTO/index.html` | The whole page listing every Toyota series |
| `car_from_japan/supra_newest.html` | `carfromjapan.com/cheap-used-toyota-supra-for-sale?sort=-createdAt&limit=50&page=2` | A page holding three real listing records from the embedded data |
| `car_from_japan/toyota_models.html` | `carfromjapan.com/cheap-used-toyota-for-sale` | A page holding every Toyota model record from the embedded data |
| `goo_net/supra_page1.html` | `goo-net-exchange.com/usedcars/TOYOTA/SUPRA/` | The heading, the result count and the first six listings |
| `goo_net/toyota_models.html` | `goo-net-exchange.com/usedcars/TOYOTA/` | The list of every Toyota model |
| `yahoo_auctions/supra_newest.html` | `auctions.yahoo.co.jp/carsearch/スープラ?auccat=26360&s1=new&o1=d` | The embedded results with the first three auctions |

The pages were captured on 26 December 2026. Prices, mileage and listing counts
in the tests are the values on those pages at that time.

## Refreshing the fixtures

When a site changes its page layout, save fresh pages and rebuild the fixtures
with the capture tool:

1. Save these pages with your browser's "Save page as" (HTML only) or `curl`:
   `goo_net_list.html`, `goo_net_models.html`, `car_sensor_list.html`,
   `car_sensor_models.html`, `car_from_japan_list.html`,
   `car_from_japan_models.html` and `yahoo_list.html`. Use the addresses in the
   table above.
2. Put them in one folder and run:

   ```text
   JDM_RADAR_CAPTURE_DIR=<folder> cargo test --test capture_fixtures -- --ignored
   ```

3. Update the values the adapter tests expect (listing IDs, prices, totals).

Fetch each page once by hand; there is no need for a loop.
