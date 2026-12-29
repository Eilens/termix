(function waitTauri() {
  if (window.__TAURI__) {
    const s = document.createElement('script');
    s.src = 'main.js';
    document.body.appendChild(s);
  } else {
    setTimeout(waitTauri, 50);
  }
})();
