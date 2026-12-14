import { mount } from 'svelte';
import App from './App.svelte';
import { installTauriBridge } from './lib/tauri-bridge';
import './styles.css';

installTauriBridge();
mount(App, { target: document.getElementById('app')! });
