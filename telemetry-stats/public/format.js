const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const one = new Intl.NumberFormat("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const two = new Intl.NumberFormat("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function count(value) {
  if (suppressed(value)) return "< 20";
  if (value === null || value === undefined || Number.isNaN(value)) return "–";
  if (Math.abs(value) < 100 && !Number.isInteger(value)) return one.format(value);
  return whole.format(value);
}

export function share(value, denominator) {
  if (suppressed(value)) return "–";
  if (value === null || value === undefined || Number.isNaN(value)) return "–";
  const percent = value * 100;
  if (Math.abs(percent - Math.round(percent)) < 1e-9 || (denominator !== undefined && denominator < 100)) return `${whole.format(percent)}%`;
  return `${Math.abs(percent) < 20 ? one.format(percent) : whole.format(percent)}%`;
}

export function ratio(value) {
  return value === null || value === undefined ? "–" : two.format(value);
}

export function seconds(percentile) {
  if (!percentile) return "–";
  if (percentile.value !== null) return `${one.format(percentile.value)} s`;
  if (percentile.at_least !== null) return `≥ ${whole.format(percentile.at_least)} s`;
  return "–";
}

export function points(value) {
  if (value === null || value === undefined) return "";
  const pts = value * 100;
  return `${pts > 0 ? "+" : pts < 0 ? "−" : ""}${one.format(Math.abs(pts))} pts`;
}

export function relative(value) {
  if (value === null || value === undefined) return "";
  const percent = value * 100;
  return `${percent > 0 ? "+" : percent < 0 ? "−" : ""}${Math.abs(percent) < 10 ? one.format(Math.abs(percent)) : whole.format(Math.abs(percent))}%`;
}

export function day(value) {
  const [, month, date] = value.split("-").map(Number);
  return `${MONTHS[month - 1]} ${date}`;
}

export function fullDay(value) {
  const [year, month, date] = value.split("-").map(Number);
  return `${MONTHS[month - 1]} ${date}, ${year}`;
}

export function suppressed(value) {
  return value !== null && typeof value === "object" && value.suppressed === true;
}

export function axisNumber(value, max) {
  if (value === 0) return "0";
  if (max >= 10_000) return `${Number.isInteger(value / 1000) ? whole.format(value / 1000) : one.format(value / 1000)}K`;
  return Number.isInteger(value) ? whole.format(value) : one.format(value);
}
