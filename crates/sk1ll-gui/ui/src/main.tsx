import React from 'react';
import ReactDOM from 'react-dom/client';
import { App } from './App';
import './style.css';

// `?mock=<scenario>` renders against a fake Daemon in a plain browser during development.
const scenario = import.meta.env.DEV ? new URLSearchParams(location.search).get('mock') : null;
if (scenario !== null) (await import('./dev/mock')).installMock(scenario);
// The webview's own menu only offers Reload and Inspect; keep it where Cut, Copy and Paste help: in text fields and on selected text.
document.addEventListener('contextmenu', event => {
  const target = event.target instanceof Element ? event.target : undefined, selection = window.getSelection();
  const onSelection = !!target && !!selection && !selection.isCollapsed && selection.containsNode(target, true);
  if (!onSelection && !target?.closest('input, textarea, [contenteditable="true"]')) event.preventDefault();
});
ReactDOM.createRoot(document.getElementById('root')!).render(<React.StrictMode><App /></React.StrictMode>);
