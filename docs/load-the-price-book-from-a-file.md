# Load the price book from a mounted file

This guide makes `adam-treasury serve` load the price book from a file. The service loads it at start, then again each
time the file's content changes. You change prices by changing the file, with no API call.

The operator's `loadPriceList` call keeps working. Both paths go through the same database function,
`ob_load_price_list`, which loads each content once ([ADR 0004](architecture/09-architecture-decisions.md)). The file
adds no rule.

## Before you start

- A price list in the YAML form `loadPriceList` takes. The form is in `crates/adam-treasury-pg/src/price_list.rs`.
- Numbers written as numbers. A quoted number such as `price_micros: "150"` is refused as a malformed price list, at its
  line and column. Write `150`. The YAML parser, serde-saphyr 3, does not turn a quoted string into a number.
- Its `effective_from` must be later than now. The database refuses a back-dated version.
- The file is at most 1 MiB, the same limit as `loadPriceList`.

## Load the file

1. Write the list to a file. The meters, models and prices below are examples:

   ```yaml
   effective_from: "2027-01-01T00:00:00Z"
   meters:
     - name: tokens.input
       unit: token
       dimensions: [model]
   prices:
     - meter: tokens.input
       currency: EUR
       dimensions: {model: example-small}
       price_micros: 150
       per: 1000000
   ```

2. Name the file in the configuration file:

   ```yaml
   price_book:
     file: /etc/adam-treasury/price-book/price-book.yaml
     every: 30s        # optional; 5s to 1h, default 30s
   ```

3. Start the service:

   ```sh
   adam-treasury serve --config /etc/adam-treasury/config.yaml
   ```

   At start it prints where it reads the file. Then it prints the version it loaded and when that version takes effect.

4. To change prices, write a new list with a later `effective_from` to the same file. The service loads it at its next
   read, within `every`.

## Mount the file with the Helm chart

1. Put the list in a ConfigMap of your own:

   ```sh
   kubectl create configmap billing-price-book --from-file=price-book.yaml=./price-book.yaml
   ```

2. Name it in the chart's values:

   ```yaml
   treasury:
     priceBook:
       configMap: billing-price-book
       key: price-book.yaml   # the default
       every: 30s             # optional
   ```

The chart mounts the key read-only in `/etc/adam-treasury/price-book/` and writes `price_book` into the configuration
file. It mounts the directory, never a subPath, so the kubelet brings a change of the ConfigMap into the running pod.
It does so after its sync delay (*unverified*: about a minute by default). You need no restart.

## Read what happened

Each read of the file ends in one outcome. The service counts it in `treasury.price_book.loads`, with the label
`outcome`.

| Outcome | What the service did | What to do |
|---|---|---|
| `loaded` | It loaded a new version. The log names the version and when it takes effect | Nothing |
| `replayed` | The database already holds this content, after a restart or from another replica. Nothing changed | Nothing |
| `refused` | A rule refused the list, such as `back_dated`. The version in force stays. The service does not try this content again | Read the log for the rule and the line. Fix the file |
| `unreadable` | The file is missing, larger than 1 MiB, or not UTF-8 text. The service reads it again at the next tick | Fix the path or the mount |
| `failed` | The database did not answer. The service tries the same content again at the next tick | Check PostgreSQL |

When the file holds the content the service last tried, it calls nothing and counts nothing. The service keeps
serving in every case, and `/readyz` does not change.

`TreasuryPriceBookNotLoadedWarning` fires when a load was `refused` or `unreadable` in the last hour. The critical alert
fires at 10, about five minutes of a missing file at the default `every`. See
[the alert rules](../deploy/alerts/README.md).

## Load a list by hand

`loadPriceList` still loads any list, whether or not the service reads a file. The service does not undo it: it loads
the file again only when the file's content changes.
