# React browser preview bundle

`play-react.production.js` bundles React 19.3.1, React DOM 19.3.1, and their Scheduler dependency using the versions locked in the website.
Their MIT license is included in `REACT-LICENSE`.

The source entry is `../src/play_react.js`. To rebuild, run the website's locked dependency install, put a temporary copy of the entry in `apps/site` so Bun resolves the locked packages, then build that entry with this command.

```sh
bun build --target=browser --format=iife --minify \
  --define 'process.env.NODE_ENV="production"' \
  --outfile apps/native/crates/sheet-server/vendor/play-react.production.js \
  apps/site/.sheet-play-react.js
```

The desktop app serves this bundle locally. Browser Play does not need a package install or a network connection.
