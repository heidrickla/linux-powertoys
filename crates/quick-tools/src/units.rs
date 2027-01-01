use crate::calculator::{CalcError, finite};

#[derive(Clone, Copy, PartialEq)]
enum Quantity {
    Distance,
    Duration,
    Data,
    DataRate,
}

#[derive(Clone, Copy, PartialEq)]
enum Temperature {
    Celsius,
    Fahrenheit,
    Kelvin,
}

enum Scale {
    Linear(Quantity, f64),
    Temperature(Temperature),
}

struct Unit {
    label: &'static str,
    aliases: &'static [&'static str],
    scale: Scale,
}

const fn linear(
    label: &'static str,
    aliases: &'static [&'static str],
    quantity: Quantity,
    scale: f64,
) -> Unit {
    Unit {
        label,
        aliases,
        scale: Scale::Linear(quantity, scale),
    }
}

const fn temperature(
    label: &'static str,
    aliases: &'static [&'static str],
    scale: Temperature,
) -> Unit {
    Unit {
        label,
        aliases,
        scale: Scale::Temperature(scale),
    }
}

const UNITS: &[Unit] = &[
    linear(
        "mm",
        &["millimeter", "millimeters"],
        Quantity::Distance,
        0.001,
    ),
    linear(
        "cm",
        &["centimeter", "centimeters"],
        Quantity::Distance,
        0.01,
    ),
    linear("m", &["meter", "meters"], Quantity::Distance, 1.0),
    linear(
        "km",
        &["kilometer", "kilometers"],
        Quantity::Distance,
        1_000.0,
    ),
    linear("in", &["inch", "inches"], Quantity::Distance, 0.0254),
    linear("ft", &["foot", "feet"], Quantity::Distance, 0.3048),
    linear("yd", &["yard", "yards"], Quantity::Distance, 0.9144),
    linear("mi", &["mile", "miles"], Quantity::Distance, 1_609.344),
    linear("nmi", &[], Quantity::Distance, 1_852.0),
    linear("ns", &[], Quantity::Duration, 1e-9),
    linear("µs", &["us", "μs"], Quantity::Duration, 1e-6),
    linear(
        "ms",
        &["millisecond", "milliseconds"],
        Quantity::Duration,
        0.001,
    ),
    linear("s", &["sec", "second", "seconds"], Quantity::Duration, 1.0),
    linear("min", &["minute", "minutes"], Quantity::Duration, 60.0),
    linear("h", &["hr", "hour", "hours"], Quantity::Duration, 3_600.0),
    linear("d", &["day", "days"], Quantity::Duration, 86_400.0),
    linear("wk", &["week", "weeks"], Quantity::Duration, 604_800.0),
    linear("bit", &["b", "bits"], Quantity::Data, 0.125),
    linear("kbit", &["kb", "Kb"], Quantity::Data, 125.0),
    linear("Mbit", &["Mb"], Quantity::Data, 125_000.0),
    linear("Gbit", &["Gb"], Quantity::Data, 125_000_000.0),
    linear("Tbit", &["Tb"], Quantity::Data, 125_000_000_000.0),
    linear("B", &["byte", "bytes"], Quantity::Data, 1.0),
    linear("kB", &["KB"], Quantity::Data, 1_000.0),
    linear("MB", &[], Quantity::Data, 1_000_000.0),
    linear("GB", &[], Quantity::Data, 1_000_000_000.0),
    linear("TB", &[], Quantity::Data, 1_000_000_000_000.0),
    linear("KiB", &[], Quantity::Data, 1_024.0),
    linear("MiB", &[], Quantity::Data, 1_048_576.0),
    linear("GiB", &[], Quantity::Data, 1_073_741_824.0),
    linear("TiB", &[], Quantity::Data, 1_099_511_627_776.0),
    linear("bit/s", &["bps", "b/s"], Quantity::DataRate, 0.125),
    linear(
        "kbit/s",
        &["kbps", "Kbps", "kb/s"],
        Quantity::DataRate,
        125.0,
    ),
    linear("Mbit/s", &["Mbps", "Mb/s"], Quantity::DataRate, 125_000.0),
    linear(
        "Gbit/s",
        &["Gbps", "Gb/s"],
        Quantity::DataRate,
        125_000_000.0,
    ),
    linear(
        "Tbit/s",
        &["Tbps", "Tb/s"],
        Quantity::DataRate,
        125_000_000_000.0,
    ),
    linear("B/s", &["Bps"], Quantity::DataRate, 1.0),
    linear(
        "kB/s",
        &["KB/s", "kBps", "KBps"],
        Quantity::DataRate,
        1_000.0,
    ),
    linear("MB/s", &["MBps"], Quantity::DataRate, 1_000_000.0),
    linear("GB/s", &["GBps"], Quantity::DataRate, 1_000_000_000.0),
    linear("TB/s", &["TBps"], Quantity::DataRate, 1_000_000_000_000.0),
    linear("KiB/s", &["KiBps"], Quantity::DataRate, 1_024.0),
    linear("MiB/s", &["MiBps"], Quantity::DataRate, 1_048_576.0),
    linear("GiB/s", &["GiBps"], Quantity::DataRate, 1_073_741_824.0),
    linear("TiB/s", &["TiBps"], Quantity::DataRate, 1_099_511_627_776.0),
    temperature(
        "°C",
        &["C", "c", "°c", "Celsius", "celsius"],
        Temperature::Celsius,
    ),
    temperature(
        "°F",
        &["F", "f", "°f", "Fahrenheit", "fahrenheit"],
        Temperature::Fahrenheit,
    ),
    temperature("K", &["Kelvin", "kelvin"], Temperature::Kelvin),
];

fn unit(name: &str) -> Result<&'static Unit, CalcError> {
    UNITS
        .iter()
        .find(|unit| unit.label == name || unit.aliases.contains(&name))
        .ok_or(CalcError::UnknownUnit)
}

pub(crate) fn convert(
    value: f64,
    source: &str,
    target: &str,
) -> Result<(f64, &'static str), CalcError> {
    let source = unit(source)?;
    let target = unit(target)?;
    let value = match (&source.scale, &target.scale) {
        (Scale::Linear(from, from_scale), Scale::Linear(to, to_scale)) if from == to => {
            value * (from_scale / to_scale)
        }
        (Scale::Temperature(from), Scale::Temperature(to)) => {
            convert_temperature(value, *from, *to)?
        }
        _ => return Err(CalcError::IncompatibleUnits),
    };
    Ok((finite(value)?, target.label))
}

fn convert_temperature(value: f64, from: Temperature, to: Temperature) -> Result<f64, CalcError> {
    use Temperature::{Celsius, Fahrenheit, Kelvin};

    let absolute_zero = match from {
        Celsius => -273.15,
        Fahrenheit => -459.67,
        Kelvin => 0.0,
    };
    if value < absolute_zero {
        return Err(CalcError::BelowAbsoluteZero);
    }
    Ok(match (from, to) {
        (Celsius, Fahrenheit) => value.mul_add(1.8, 32.0),
        (Fahrenheit, Celsius) => (value - 32.0) / 1.8,
        (Celsius, Kelvin) => value + 273.15,
        (Kelvin, Celsius) => value - 273.15,
        (Fahrenheit, Kelvin) => (value + 459.67) / 1.8,
        (Kelvin, Fahrenheit) => value.mul_add(1.8, -459.67),
        _ => value,
    })
}
