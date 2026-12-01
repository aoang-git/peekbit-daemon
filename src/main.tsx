import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './index.css';

if (!(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
  document.body.classList.add('browser-preview');
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
