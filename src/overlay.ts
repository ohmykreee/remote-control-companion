import { mount } from 'svelte';
import VrOverlay from './lib/vr-overlay/VrOverlay.svelte';
import '@fontsource-variable/inter';
import '@fontsource-variable/jetbrains-mono';
import '@fontsource-variable/noto-sans-sc';
import 'photoswipe/style.css';
import './overlay.css';

document.documentElement.style.background = 'transparent';
document.body.style.background = 'transparent';

const app = mount(VrOverlay, {
  target: document.getElementById('overlay')!,
});

export default app;
