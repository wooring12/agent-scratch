import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// 개발 서버(npm run dev)에서는 /api 를 백엔드로 넘긴다. 배포본은 nginx가 같은 일을 한다.
export default defineConfig({
  base: "./", // 관문 뒤 하위 경로(/agent-scratch/)에서도 열리게 자산 주소를 상대 경로로 만든다
  plugins: [react()],
  server: { host: "127.0.0.1", port: 4542, proxy: { "/api": "http://127.0.0.1:4541" } },
});
