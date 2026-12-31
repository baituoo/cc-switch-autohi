# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | 한국어 | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Português-BR](README_BR.md) | [변경 이력](CHANGELOG.md)

**4.0.66 · AutoHi.1 · Windows x64** · [AutoHi 소스 코드(autohi 브랜치)](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

[CC Switch v4.0.66](https://github.com/farion1231/cc-switch/blob/v4.0.66/README_KO.md)를 기반으로 baituoo가 독립적으로 관리하는 비공식 포크입니다. CC Switch 개발팀과 OpenAI의 공식 승인을 받지 않았습니다.

**업그레이드 안내**　공유 데이터 폴더를 먼저 백업하세요. 4.0.66와 4.0.65는 모두 데이터베이스 버전 32를 사용합니다. 8.3.0에서 업그레이드하면 버전 31에서 32로 변경됩니다. 8.3.0으로 돌아가려면 이전 백업이 필요합니다. 작업을 재개하려면 Codex와 세션을 활성화하세요.

## 기능

- 사용 한도가 초기화된 후 보낼 메시지(예를 들어 `hi`)를 계정별로 설정하거나 여러 계정에 한꺼번에 적용할 수 있습니다. 모델, 추론 강도, Codex 데스크톱 앱의 대화도 선택할 수 있습니다.
- 한도를 모두 사용하면 자동으로 계정을 전환하고 Codex 데스크톱 앱을 다시 시작할 수 있습니다. 대화 재개를 켜면 한도 때문에 중단된 대화를 차례로 이어갑니다. 기본 재개 메시지 `继续`는 원하는 문구로 바꿀 수 있습니다.
- 5시간 잔여량이 가장 많은 계정을 우선하며, 같으면 더 빨리 초기화되는 계정을 선택합니다. 인증 센터에서 현재 직접 연결 계정, 전환 대상, 복구 대기열과 실패 원인을 확인할 수 있습니다.

## 설치 및 사용

1. 설치와 업데이트는 [AutoHi 릴리스 페이지](https://github.com/baituoo/cc-switch-autohi/releases)에서 직접 파일을 다운로드해 진행합니다. 아직 배포 파일이 없다면 [빌드 안내서](docs/AUTOHI_RELEASE.md)를 따라 소스에서 빌드할 수 있습니다.
2. 배포 파일에는 코드 서명이 없습니다. `SHA256SUMS.txt`와 해시를 대조한 뒤 MSI를 실행하거나 ZIP을 풀고 `cc-switch.exe`를 실행하세요.
3. 인증 센터에서 Codex 계정을 추가하고 메시지와 전송 대상을 확인한 후 자동화를 켜세요. 자세한 내용은 [사용 안내서](docs/AUTOHI.md)(중국어 간체)를 참고하세요.

## 데이터 및 권한

AutoHi는 포터블 버전도 기존 CC Switch와 로컬 설정을 공유합니다. 먼저 백업하고 두 버전을 동시에 실행하지 마세요. 대화를 지정하지 않으면 각 계정에서 백그라운드로 메시지를 보낼 수 있습니다. 대화를 지정하면 전송 계정과 데스크톱 앱의 현재 계정이 일치해야 합니다.

자동 전송은 사용 한도를 소모합니다. 계정 전환 후 대화를 재개하면 이전 대화 내용이 새 계정에 전송되거나 데스크톱 앱의 권한과 도구로 파일이 변경될 수 있습니다. 권한이 있는 계정과 프로젝트만 사용하고 서비스 약관을 준수하세요.

## 라이선스 및 의견 보내기

[MIT 라이선스](LICENSE)를 따릅니다. [비공식 포크 안내 및 기여자 정보](NOTICE.md)를 확인하세요. 이 포크에서 발생한 문제는 토큰, 계정 정보, 비공개 대화 내용을 제거한 후 [AutoHi Issues](https://github.com/baituoo/cc-switch-autohi/issues)에 알려 주세요.
