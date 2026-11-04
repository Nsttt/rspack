// A plain JS loader, to check native and JS loaders chain both ways.
module.exports = function (source) {
  return source ? `${source} (via JS)` : source;
};
