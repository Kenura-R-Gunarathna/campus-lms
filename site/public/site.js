// Points the first button at the download for this computer. Phones keep the list.
const ua = navigator.userAgent;
const phone = /Android|iPhone|iPad|Mobile/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
const id = phone ? '' : /Windows/.test(ua) ? 'windows' : /Macintosh/.test(ua) ? 'mac' : /Linux|X11/.test(ua) ? 'linux' : '';
const get = document.querySelector('#get'), other = document.querySelector('#other');
if (id) {
  const link = document.querySelector(`#${id} .btn`);
  get.textContent = link.textContent;
  get.href = link.href;
  other.innerHTML = '<a href="#download">Other systems and how to open it</a>';
  // The steps for opening it are further down, so go there while it downloads.
  get.addEventListener('click', () => setTimeout(() => { location.hash = id; }, 600));
} else if (phone) other.textContent = 'For Windows, Mac and Linux computers. There is no phone app.';
fetch('https://api.github.com/repos/Kenura-R-Gunarathna/campus-lms/releases/latest').then((r) => r.ok && r.json()).then((r) => {
  if (/^v[\d.]+$/.test(r?.tag_name)) document.querySelector('#version').textContent = r.tag_name.slice(1);
}).catch(() => {});
