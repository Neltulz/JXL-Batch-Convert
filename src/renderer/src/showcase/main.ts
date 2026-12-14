import { mount } from 'svelte';
import Showcase from './Showcase.svelte';
import '../styles.css';

if (import.meta.env.DEV) mount(Showcase, { target: document.getElementById('showcase')! });
