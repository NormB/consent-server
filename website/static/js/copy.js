// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
// A Copy button in the bar above each command and example of the documentation, so it can be pasted
// without selecting it by hand. What a command prints has none. Without JavaScript, or without the
// clipboard (a page served over plain HTTP from another host), there is no
// button. The button says "Copied" for two seconds once the text is on the
// clipboard; it is a button, so a screen reader reads the new text.
(function () {
  "use strict";
  function start() {
    if (!navigator.clipboard || !window.isSecureContext) {
      return;
    }
    var bars = document.querySelectorAll(".doc-body .code:not(.code-output) > .code-bar");
    Array.prototype.forEach.call(bars, function (bar) {
      var code = bar.parentElement.querySelector("code");
      var button = document.createElement("button");
      button.type = "button";
      button.className = "copy";
      button.textContent = "Copy";
      var timer = null;
      button.addEventListener("click", function () {
        navigator.clipboard.writeText(code.innerText.replace(/\n$/, "")).then(function () {
          button.textContent = "Copied";
          clearTimeout(timer);
          timer = setTimeout(function () {
            button.textContent = "Copy";
          }, 2000);
        }, function () {
          button.textContent = "Failed";
        });
      });
      bar.appendChild(button);
    });
  }
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start);
  } else {
    start();
  }
})();
