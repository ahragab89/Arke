// The worker is a realm of its own, so the helpers pdf.js expects have to be filled in there too
// before pdf.js's worker code runs.
import "./compat.mjs";
import "./pdf.worker.min.mjs";
