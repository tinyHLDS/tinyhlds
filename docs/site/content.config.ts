import { docsSchema } from '@astrojs/starlight/schema';
import { defineCollection } from 'astro:content';
import type { LoaderContext } from 'astro/loaders';
import { pathToFileURL } from 'node:url';
import { files, page, slug, SRC } from './pages.mjs';

/** On every page until the first release: the links to downloads lead nowhere yet. */
const banner = {
  content: 'There is no release to download yet. Until then, build tinyhlds from its source.',
};

/** What the start page shows above its text. */
const start = (base: string) => ({
  template: 'splash',
  head: [{ tag: 'title', content: 'tinyhlds: a Counter-Strike 1.6 server in Rust' }],
  hero: {
    image: { html: `<img src="${base}favicon.svg" alt="" width="260" height="260">` },
    tagline: 'A Counter-Strike 1.6 dedicated server in Rust, with mods in Lua.',
    actions: [
      { text: 'Install and start', link: `${base}start/install/`, icon: 'right-arrow' },
      { text: 'Write a mod', link: `${base}mods/setup/`, variant: 'secondary' },
      { text: 'Lua API', link: `${base}lua/`, variant: 'minimal' },
    ],
  },
});

async function load({ store, config, parseData, renderMarkdown, generateDigest }: LoaderContext) {
  const base = `${config.base.replace(/\/$/, '')}/`;
  store.clear();
  for (const file of files()) {
    const { body, ...head } = page(file, base);
    const id = slug(file);
    const data = await parseData({ id, data: { ...head, banner, ...(id === 'index' && start(base)) } });
    const rendered = await renderMarkdown(body, { fileURL: pathToFileURL(SRC + file) });
    store.set({ id, data, body, rendered, filePath: `src/${file}`, digest: generateDigest(body) });
  }
}

export const collections = {
  docs: defineCollection({
    schema: docsSchema(),
    loader: {
      name: 'docs-src',
      async load(context) {
        await load(context);
        context.watcher?.add(SRC);
        context.watcher?.on('change', (file) => file.startsWith(SRC) && load(context));
      },
    },
  }),
};
