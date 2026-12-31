import starlight from '@astrojs/starlight';
import { defineConfig } from 'astro/config';
import { sidebar } from './site/pages.mjs';

const REPOSITORY = 'https://github.com/tinyHLDS/tinyhlds';

export default defineConfig({
  site: 'https://tinyhlds.github.io',
  base: '/tinyhlds',
  trailingSlash: 'always',
  // The text pages are in src/, without anything of the site. The site itself is in site/.
  srcDir: './site',
  outDir: '../target/site',
  cacheDir: '../target/site-cache',
  integrations: [
    starlight({
      title: 'tinyhlds',
      description: 'A Counter-Strike 1.6 dedicated server in Rust, with mods in Lua',
      favicon: '/favicon.svg',
      logo: { src: './public/favicon.svg', alt: '' },
      social: [{ icon: 'github', label: 'GitHub', href: REPOSITORY }],
      editLink: { baseUrl: `${REPOSITORY}/edit/master/docs/` },
      customCss: ['./site/styles/site.css'],
      sidebar: sidebar(),
    }),
  ],
});
