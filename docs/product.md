# Highlight — продукт

Лёгкая утилита для пользователей Windows 11: разметить экран и [сохранить его кнопкой камеры или выбрать область через `Win+Shift+S`](../openspec/changes/h1-mvp/specs/snipping-capture/spec.md). Камера в плане MVP сохраняет изображение напрямую, не вызывая «Ножницы». Интерфейс ориентирован на [Fluent Design](https://learn.microsoft.com/en-us/windows/apps/design/); скорость и потребление ресурсов проверяются измерениями. Обратная совместимость не обязательна.

[Активное предложение MVP](../openspec/changes/h1-mvp/proposal.md) определяет границы, сценарии, статус макета и условия перехода к реализации. Rust + GPUI — обязательный стек основного приложения: собственный интерфейс поставляемого Highlight должен работать на GPUI. [Граница с Windows API и критерий приёмки](../openspec/changes/h1-mvp/specs/windows-lifecycle/spec.md#requirement-собственный-интерфейс-на-rust-и-gpui).
