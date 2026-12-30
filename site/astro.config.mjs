import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import linksValidator from 'starlight-links-validator';

export default defineConfig({
  site: 'https://gnp50.github.io',
  base: '/spanscope',
  trailingSlash: 'always',
  integrations: [
    starlight({
      title: 'spanscope',
      description: 'A profiler that suggests what to change, not only where the time goes.',
      social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/GNP50/spanscope' }],
      customCss: ['./src/styles/site.css'],
      // The live reports are made by scripts/check_examples.py, not by Astro.
      plugins: [linksValidator({ exclude: ['/spanscope/reports/**'] })],
      sidebar: [
        { label: 'Start', items: ['start/first-profile', 'start/live-reports', 'start/something-else'] },
        {
          label: 'Guides',
          items: [
            'guides/record',
            'guides/report',
            'guides/cache',
            'guides/parallelism',
            'guides/growth',
            'guides/hidden-costs',
            'guides/objects',
            'guides/patterns',
            'guides/compare',
            'guides/catalog',
          ],
        },
        { label: 'Languages', items: [{ autogenerate: { directory: 'languages' } }] },
        { label: 'Reference', items: [{ autogenerate: { directory: 'reference' } }] },
        { label: 'Project', items: [{ autogenerate: { directory: 'project' } }] },
      ],
    }),
  ],
});
