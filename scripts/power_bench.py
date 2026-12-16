"""Compare matched battery runtime trials from a local CSV file."""

import argparse
import csv
from statistics import median_high, median_low


CONDITIONS = ("device_id", "battery_id", "workload_id", "conditions_id")
COLUMNS = (
    "source", "pair", "position", "firmware", "build_id", *CONDITIONS,
    "supply", "status", "seconds",
)


def positive_int(value):
    if not (value.isascii() and value.isdecimal()):
        raise ValueError("expected a positive whole number")
    number = int(value)
    if number < 1:
        raise ValueError("expected a positive whole number")
    return number


def read_trials(handle, expected_pairs, timeout_s):
    """Return the source and ordered pairs of elapsed seconds (stock, EchoLab)."""
    reader = csv.DictReader(handle, strict=True, restkey="_extra")
    fields = reader.fieldnames or []
    if len(fields) != len(COLUMNS) or set(fields) != set(COLUMNS):
        raise ValueError("CSV header must contain each required column exactly once")

    pairs = {}
    builds = {}
    campaign = None
    for row in reader:
        location = f"CSV line {reader.line_num}"
        if "_extra" in row or any(not row[field] or not row[field].strip()
                                  for field in COLUMNS):
            raise ValueError(f"{location}: missing, blank, or extra field")
        row = {field: value.strip() for field, value in row.items()}
        source, firmware = row["source"], row["firmware"]
        if source not in ("mock", "recorded"):
            raise ValueError(f"{location}: source must be mock or recorded")
        if firmware not in ("stock", "echolab"):
            raise ValueError(f"{location}: firmware must be stock or echolab")
        if row["supply"] != "battery" or row["status"] != "complete":
            raise ValueError(f"{location}: trial must be complete and battery-only")
        try:
            pair = positive_int(row["pair"])
            position = positive_int(row["position"])
            seconds = positive_int(row["seconds"])
        except ValueError as error:
            raise ValueError(f"{location}: invalid pair, position, or seconds") from error
        if pair > expected_pairs or position > 2:
            raise ValueError(f"{location}: pair or position outside the declared schedule")
        if seconds >= timeout_s:
            raise ValueError(f"{location}: runtime must finish before the declared timeout")

        identity = (source, *(row[field] for field in CONDITIONS))
        if campaign is None:
            campaign = identity
        if identity != campaign:
            raise ValueError(f"{location}: mixed sources or unmatched campaign conditions")

        if builds.setdefault(firmware, row["build_id"]) != row["build_id"]:
            raise ValueError(f"{location}: build changed within the {firmware} arm")
        trials = pairs.setdefault(pair, {})
        if firmware in trials:
            raise ValueError(f"{location}: duplicate {firmware} trial in pair {pair}")
        trials[firmware] = (position, seconds)

    if len(pairs) != expected_pairs or any(len(trials) != 2 for trials in pairs.values()):
        raise ValueError("incomplete campaign: expected one stock and one EchoLab trial per pair")
    if builds["stock"] == builds["echolab"]:
        raise ValueError("stock and EchoLab must have distinct build IDs")

    runtimes = []
    for pair in range(1, expected_pairs + 1):
        trials = pairs[pair]
        stock_position, stock_seconds = trials["stock"]
        echo_position, echo_seconds = trials["echolab"]
        if stock_position == echo_position:
            raise ValueError(f"pair {pair}: duplicate trial position")
        if pair % 2 == 0 and stock_position == pairs[pair - 1]["stock"][0]:
            raise ValueError(f"pairs {pair - 1} and {pair}: expected opposite run orders")
        runtimes.append((stock_seconds, echo_seconds))
    return campaign[0], runtimes


def print_summary(source, runtimes):
    if source == "mock":
        print("MOCK DATA — synthetic example, no device measurements")
    else:
        print("RECORDED DATA — operator-supplied runtimes")
    print("Pair  Stock (s)  EchoLab (s)  EchoLab minus stock (s)")
    deltas = []
    for pair, (stock, echolab) in enumerate(runtimes, 1):
        delta = echolab - stock
        deltas.append(delta)
        print(f"{pair:>4}  {stock:>9}  {echolab:>11}  {delta:>+23}")

    # Display the exact median of whole-second deltas, including half seconds.
    doubled_median = median_low(deltas) + median_high(deltas)
    whole, half = divmod(abs(doubled_median), 2)
    sign = "+" if doubled_median >= 0 else "-"
    median = f"{sign}{whole}" + (".5" if half else "")
    print(f"{len(deltas)} pairs. Paired delta median {median} s, "
          f"range {min(deltas):+} to {max(deltas):+} s.")
    print("Descriptive summary for this device, build pair, and workload.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv_file", help="local CSV containing one row per trial")
    parser.add_argument("--pairs", type=positive_int, required=True,
                        help="predeclared even number of pairs")
    parser.add_argument("--timeout-s", type=positive_int, required=True,
                        help="predeclared per-trial timeout in whole seconds")
    args = parser.parse_args(argv)
    if args.pairs < 2 or args.pairs % 2:
        parser.error("--pairs must be even and at least 2")
    if args.timeout_s < 2:
        parser.error("--timeout-s must be at least 2")
    try:
        with open(args.csv_file, encoding="utf-8-sig", newline="") as handle:
            result = read_trials(handle, args.pairs, args.timeout_s)
    except (OSError, UnicodeError, csv.Error, ValueError) as error:
        parser.error(str(error))
    print_summary(*result)


if __name__ == "__main__":
    main()
