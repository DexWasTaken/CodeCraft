import express from 'express';

const app = express();
const port = Number(process.env.PORT ?? 3000);

app.get('/', (_request, response) => {
  response.send('<h1>Hello, world!</h1>');
});

app.get('/api/time', (_request, response) => {
  response.json({ now: new Date().toISOString() });
});

app.listen(port, () => {
  console.log(`Open http://localhost:${port}`);
});
