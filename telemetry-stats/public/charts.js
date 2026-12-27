import { axisNumber, count, day } from "/format.js";

const NS = "http://www.w3.org/2000/svg";
const tip = () => document.getElementById("tip");

export function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs)) {
    if (value === null || value === undefined || value === false) continue;
    if (key === "class") node.className = value;
    else if (key === "text") node.textContent = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key.startsWith("--")) node.style.setProperty(key, value);
    else node.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

function svg(tag, attrs = {}, ...children) {
  const node = document.createElementNS(NS, tag);
  for (const [key, value] of Object.entries(attrs)) if (value !== null && value !== undefined) node.setAttribute(key, value);
  for (const child of children.flat()) if (child) node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  return node;
}

export function showTip(html, x, y) {
  const box = tip();
  box.replaceChildren(...html);
  box.hidden = false;
  const rect = box.getBoundingClientRect();
  const left = Math.min(window.innerWidth - rect.width - 8, Math.max(8, x + 14));
  const top = y + rect.height + 24 > window.innerHeight ? y - rect.height - 12 : y + 16;
  box.style.left = `${left}px`;
  box.style.top = `${Math.max(8, top)}px`;
}

export function hideTip() {
  tip().hidden = true;
}

export function tipRows(title, rows) {
  return [el("strong", { text: title }), ...rows.map(([label, value]) => el("div", { class: "row" }, el("span", { text: label }), el("b", { text: value })))];
}

export function attachTip(node, build) {
  node.addEventListener("pointerenter", (event) => showTip(build(), event.clientX, event.clientY));
  node.addEventListener("pointermove", (event) => showTip(build(), event.clientX, event.clientY));
  node.addEventListener("pointerleave", hideTip);
  node.addEventListener("focus", () => {
    const rect = node.getBoundingClientRect();
    showTip(build(), rect.left, rect.bottom);
  });
  node.addEventListener("blur", hideTip);
}

function niceMax(value) {
  if (value <= 0) return 1;
  const power = 10 ** Math.floor(Math.log10(value));
  for (const step of [1, 1.2, 1.6, 2, 3, 4, 6, 8, 10]) if (step * power >= value) return step * power;
  return 10 * power;
}

const observers = new WeakMap();

export function mount(container, height, draw) {
  container.classList.add("chart");
  const render = () => {
    const width = Math.max(280, Math.floor(container.clientWidth));
    container.replaceChildren(draw(width, height));
  };
  observers.get(container)?.disconnect();
  let last = 0;
  const observer = new ResizeObserver(() => {
    const width = Math.floor(container.clientWidth);
    if (width === last) return;
    last = width;
    render();
  });
  observers.set(container, observer);
  observer.observe(container);
}

export function lineChart({ days, series, annotations = [], anomalies = [], format = count, xFormat = day, yMax = null, label, describe }) {
  return (width, height) => {
    const pad = { top: annotations.length > 0 ? 44 : 16, right: 132, bottom: 26, left: 48 };
    if (width < 620) pad.right = 16;
    const plotW = width - pad.left - pad.right;
    const plotH = height - pad.top - pad.bottom;
    const values = series.flatMap((item) => item.values.filter((value) => value !== null && value !== undefined));
    const top = yMax ?? Math.max(0, ...values);
    const max = niceMax(top > 0 ? top : 1);
    const x = (index) => pad.left + (days.length === 1 ? plotW / 2 : (index / (days.length - 1)) * plotW);
    const y = (value) => pad.top + plotH - (value / max) * plotH;
    const root = svg("svg", { viewBox: `0 0 ${width} ${height}`, height, role: "img", "aria-label": label });
    root.append(svg("title", {}, label), svg("desc", {}, describe));
    for (let tick = 0; tick <= 4; tick += 1) {
      const value = (max / 4) * tick;
      root.append(svg("line", { class: tick === 0 ? "axis" : "grid", x1: pad.left, x2: pad.left + plotW, y1: y(value), y2: y(value) }));
      root.append(svg("text", { x: pad.left - 8, y: y(value) + 4, "text-anchor": "end" }, format === count ? axisNumber(value, max) : format(value)));
    }
    const every = Math.max(1, Math.ceil(days.length / Math.max(2, Math.floor(plotW / 78))));
    days.forEach((value, index) => {
      if ((days.length - 1 - index) % every !== 0) return;
      root.append(svg("text", { x: x(index), y: height - 6, "text-anchor": index === days.length - 1 ? "end" : "middle" }, xFormat(value)));
    });
    const rowEnds = [-Infinity, -Infinity];
    for (const note of [...annotations].sort((a, b) => a.day.localeCompare(b.day))) {
      const index = days.indexOf(note.day);
      if (index < 0) continue;
      const span = note.label.length * 6.4 + 12;
      const flip = x(index) + span > pad.left + plotW + pad.right - 8;
      const from = flip ? x(index) - span : x(index);
      const row = rowEnds.findIndex((end) => from >= end);
      root.append(svg("line", { class: "annotation", x1: x(index), x2: x(index), y1: row < 0 ? pad.top - 4 : pad.top - 10 - row * 16, y2: pad.top + plotH }));
      if (row < 0) continue;
      rowEnds[row] = from + span;
      root.append(svg("text", { class: "annotation-label", x: x(index) + (flip ? -5 : 5), y: pad.top - 10 - row * 16, "text-anchor": flip ? "end" : "start" }, note.label));
    }
    const ends = [];
    for (const item of series) {
      let path = "";
      let pen = false;
      const first = item.values.findIndex((value) => value !== null && value !== undefined);
      item.values.forEach((value, index) => {
        if (value === null || value === undefined) {
          pen = false;
          return;
        }
        path += `${pen ? "L" : "M"}${x(index).toFixed(1)} ${y(value).toFixed(1)}`;
        pen = true;
      });
      if (path === "") continue;
      const last = item.values.length - 1 - [...item.values].reverse().findIndex((value) => value !== null && value !== undefined);
      if (item.wash) root.append(svg("path", { class: "wash", d: `${path}L${x(last).toFixed(1)} ${y(0)}L${x(first).toFixed(1)} ${y(0)}Z` }));
      root.append(svg("path", { class: `series s-${item.style}`, d: path }));
      root.append(svg("circle", { class: `dot d-${item.style}`, cx: x(last), cy: y(item.values[last]), r: 4 }));
      ends.push({ label: item.label, value: item.values[last], at: y(item.values[last]) });
    }
    if (width >= 620) {
      ends.sort((a, b) => a.at - b.at);
      for (let i = 1; i < ends.length; i += 1) if (ends[i].at - ends[i - 1].at < 30) ends[i].at = ends[i - 1].at + 30;
      for (const end of ends) {
        root.append(svg("text", { class: "end-label", x: pad.left + plotW + 10, y: end.at + 1 }, format(end.value)));
        root.append(svg("text", { x: pad.left + plotW + 10, y: end.at + 15 }, end.label));
      }
    }
    for (const mark of anomalies) {
      const index = days.indexOf(mark.day);
      const target = series.find((item) => item.id === mark.series);
      if (index < 0 || !target || target.values[index] === null || target.values[index] === undefined) continue;
      root.append(svg("circle", { class: "anomaly", cx: x(index), cy: y(target.values[index]), r: 7 }));
    }
    const cross = svg("line", { class: "cross", y1: pad.top, y2: pad.top + plotH, visibility: "hidden" });
    const hit = svg("rect", { x: pad.left, y: pad.top, width: plotW, height: plotH, fill: "transparent", tabindex: 0, "aria-label": `${label}. Use the arrow keys to read each day.` });
    let current = days.length - 1;
    const show = (index, clientX, clientY) => {
      current = Math.max(0, Math.min(days.length - 1, index));
      cross.setAttribute("x1", x(current));
      cross.setAttribute("x2", x(current));
      cross.setAttribute("visibility", "visible");
      const rows = series.filter((item) => item.values[current] !== null && item.values[current] !== undefined).map((item) => [item.label, format(item.values[current])]);
      for (const note of annotations) if (note.day === days[current]) rows.push([note.kind, note.label]);
      for (const mark of anomalies) if (mark.day === days[current]) rows.push(["Unusual", mark.text]);
      showTip(tipRows(xFormat(days[current]), rows), clientX, clientY);
    };
    const leave = () => {
      cross.setAttribute("visibility", "hidden");
      hideTip();
    };
    hit.addEventListener("pointermove", (event) => {
      const rect = hit.getBoundingClientRect();
      show(Math.round(((event.clientX - rect.left) / rect.width) * (days.length - 1)), event.clientX, event.clientY);
    });
    hit.addEventListener("pointerleave", leave);
    hit.addEventListener("blur", leave);
    hit.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      event.preventDefault();
      const rect = hit.getBoundingClientRect();
      const next = current + (event.key === "ArrowLeft" ? -1 : 1);
      show(next, rect.left + (Math.max(0, Math.min(days.length - 1, next)) / Math.max(1, days.length - 1)) * rect.width, rect.top + 20);
    });
    root.append(cross, hit);
    return root;
  };
}
