// Reads the text pages of docs/src for Starlight. They stay plain Markdown: GitHub shows them,
// tests run their examples, and SUMMARY.md is the one list of the pages and their order.
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const SRC = fileURLToPath(new URL('../src/', import.meta.url));

/** The address of a page inside the site: `lua/index.md` is `lua`. */
export const slug = (file) => file.replace(/\.md$/, '').replace(/\/index$/, '');

/** Every text page, as a path inside docs/src. */
export const files = () =>
  readdirSync(SRC, { recursive: true })
    .map((file) => file.split(path.sep).join('/'))
    .filter((file) => file.endsWith('.md') && file !== 'SUMMARY.md')
    .sort();

/** The title, the first paragraph and the text of a page, with its links made for the site. */
export function page(file, base) {
  const text = readFileSync(SRC + file, 'utf8');
  const heading = /^# (.+)\n/m.exec(text);
  if (!heading) throw new Error(`docs/src/${file} has no title`);
  let fenced = false;
  const body = text
    .slice(heading.index + heading[0].length)
    .split('\n')
    .map((line) => {
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      return fenced ? line : line.replace(/\]\(([^):\s]+\.md)(#[^)]*)?\)/g, link);
    })
    .join('\n');
  function link(_, target, anchor = '') {
    const to = slug(path.posix.join(path.posix.dirname(file), target));
    return `](${base}${to === 'index' ? '' : `${to}/`}${anchor})`;
  }
  const first = body.trim().split(/\n\s*\n/)[0];
  return { title: plain(heading[1]), description: /^[\w`[]/.test(first) ? plain(first) : undefined, body };
}

const plain = (text) =>
  text.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[`*]/g, '').replace(/\s+/g, ' ');

/** The side menu, from SUMMARY.md. The long Lua API is split into functions, events and values. */
export function sidebar() {
  const groups = [];
  for (const line of readFileSync(`${SRC}SUMMARY.md`, 'utf8').split('\n')) {
    const heading = /^# (.+)$/.exec(line);
    const entry = /^- \[(.+)\]\((.+)\)$/.exec(line);
    if (heading && heading[1] !== 'Summary') groups.push({ label: heading[1], items: [] });
    if (entry) groups.at(-1).items.push({ label: entry[1], slug: slug(entry[2]) });
  }
  const lua = groups.find((group) => group.label === 'Lua API');
  const part = (label, prefix) => ({
    label,
    collapsed: true,
    items: lua.items.filter((item) => item.slug.startsWith(prefix)),
  });
  const [events, values] = [part('Events', 'lua/on-'), part('Values', 'lua/values-')];
  const rest = lua.items.filter((item) => ![...events.items, ...values.items].includes(item));
  lua.items = [rest[0], { label: 'Functions', collapsed: true, items: rest.slice(1) }, events, values];
  return groups;
}
