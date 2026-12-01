import TokenMeter

let tokens = try TokenMeter.count("Пользователи — это наше всё.")
precondition(tokens == 9)
