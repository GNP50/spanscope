# Documentation site

Made with [Astro Starlight](https://starlight.astro.build), published at
<https://gnp50.github.io/spanscope/>.

```sh
python3 ../scripts/check_examples.py --reports public/reports   # runs the examples
npm ci
npm run dev
npm run build    # fails for links that lead nowhere
```

- `examples/<language>/` holds the code that the pages show, with
  `<Example name="growth" />`. A test runs all of it.
- `languages.json` lists the languages, in the order of the tabs.
- The table of features comes from `conformance/features.json` and
  `conformance/languages/*.json`.
