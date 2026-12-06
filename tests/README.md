# Tests Directory

cargo 통합 테스트(`cargo test`)를 두는 위치입니다. 테스트 전략의 원천은 [SPEC.md](../SPEC.md) §8입니다.

현재 구성:

1. `command_selection.rs` — MockRunner로 OS×설치상태×설치출처 매트릭스에서 엔진이 올바른 명령 문자열을 고르는지 검증 (네트워크·시스템 변경 없음)
2. `cli_smoke.rs` / `list_json.rs` — 격리된 HOME·PATH로 실제 바이너리의 도움말, 필터, JSON 출력, 읽기 전용 명령 검증
3. 각 `src/` 모듈의 단위 테스트 — 가짜 도구와 MockRunner로 탐지·설치·업데이트·검증·복구, 기준 파일 저장, 버전 비교를 오프라인 검증

Linux 실통합은 `docker/` 매트릭스(P1-009), macOS/Windows 실통합은 GitHub Actions 러너(P2-001)가 담당합니다.
