/**
 * Uses every member of `Temporal` that a pattern has. The generator of the
 * vectors runs this file with the `Temporal` of the JavaScript engine, and a
 * test runs it as part of a pattern.
 */

export function instants(ms: number, zone: string, count: number): string[] {
  const at = Temporal.Instant.fromEpochMilliseconds(ms);
  const later = at.add({ hours: count, minutes: 7 });
  const earlier = at.subtract({ seconds: count, milliseconds: 1 });
  return [
    at.toString(),
    later.toString(),
    earlier.toString(),
    `${later.epochMilliseconds} ${earlier.epochMilliseconds}`,
    `${Temporal.Instant.compare(at, later)} ${
      Temporal.Instant.compare(later, at)
    } ${Temporal.Instant.compare(at, at)}`,
    `${at.equals(later)} ${at.equals(Temporal.Instant.from(at.toString()))}`,
    at.toZonedDateTimeISO(zone).toString(),
  ];
}

export function dates(ms: number, zone: string, count: number): string[] {
  const date = Temporal.Instant.fromEpochMilliseconds(ms)
    .toZonedDateTimeISO(zone).toPlainDate();
  const later = date.add({ years: count, months: count, days: count });
  const earlier = date.subtract({ months: count, weeks: 1 });
  const built = new Temporal.PlainDate(date.year, date.month, date.day);
  return [
    date.toString(),
    `${date.year} ${date.month} ${date.day} ${date.dayOfWeek} ${date.daysInMonth}`,
    later.toString(),
    earlier.toString(),
    date.add({ months: -count }).toString(),
    `${date.until(later).days} ${date.since(later).days}`,
    `${Temporal.PlainDate.compare(date, later)} ${date.equals(built)} ${
      date.equals(earlier)
    }`,
    Temporal.PlainDate.from(date.toString()).toString(),
    date.toPlainDateTime().toString(),
    date.toZonedDateTime(zone).toString(),
  ];
}

export function localTimes(ms: number, zone: string, count: number): string[] {
  const time = Temporal.Instant.fromEpochMilliseconds(ms)
    .toZonedDateTimeISO(zone).toPlainDateTime();
  const built = new Temporal.PlainDateTime(
    time.year,
    time.month,
    time.day,
    time.hour,
    time.minute,
  );
  const later = time.add({ months: count, hours: count, minutes: 59 });
  return [
    time.toString(),
    `${time.year} ${time.month} ${time.day} ${time.dayOfWeek} ${time.daysInMonth}`,
    `${time.hour} ${time.minute} ${time.second} ${time.millisecond}`,
    built.toString(),
    later.toString(),
    time.subtract({ days: count, milliseconds: count }).toString(),
    `${Temporal.PlainDateTime.compare(time, later)} ${time.equals(built)}`,
    Temporal.PlainDateTime.from(time.toString()).toString(),
    time.toPlainDate().toString(),
    time.toZonedDateTime(zone).toString(),
  ];
}

export function zonedTimes(ms: number, zone: string, count: number): string[] {
  const at = Temporal.Instant.fromEpochMilliseconds(ms)
    .toZonedDateTimeISO(zone);
  const later = at.add({ days: count, minutes: count });
  return [
    `${at.epochMilliseconds} ${at.timeZoneId} ${at.offset}`,
    `${at.year} ${at.month} ${at.day} ${at.dayOfWeek} ${at.daysInMonth}`,
    `${at.hour} ${at.minute} ${at.second} ${at.millisecond}`,
    later.toString(),
    at.subtract({ years: count, hours: 5 }).toString(),
    at.startOfDay().toString(),
    at.withTimeZone("Asia/Kolkata").toString(),
    `${Temporal.ZonedDateTime.compare(at, later)}`,
    Temporal.ZonedDateTime.from(at.toString()).toString(),
    at.toInstant().toString(),
    at.toPlainDate().toString(),
    at.toPlainDateTime().toString(),
  ];
}
